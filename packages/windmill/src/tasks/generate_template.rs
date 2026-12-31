// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::reports::get_reports_by_election_event_id;
use crate::postgres::reports::{Report, ReportType};
use crate::postgres::tally_session::get_tally_session_by_id;
use crate::services::ceremonies::encrypter::encrypt_file;
use crate::services::ceremonies::velvet_tally::build_ballot_images_pipe_config;
use crate::services::ceremonies::velvet_tally::build_vvpat_pipe_config;
use crate::services::ceremonies::velvet_tally::call_velvet;
use crate::services::ceremonies::velvet_tally::generate_initial_state;
use crate::services::compress::extract_archive_to_temp_dir;
use crate::services::consolidation::create_transmission_package_service::download_tally_tar_gz_to_file;
use crate::services::consolidation::zip::compress_folder_to_zip;
use crate::services::database::get_hasura_pool;
use crate::services::documents::upload_and_return_document;
use crate::services::reports::template_renderer::EReportEncryption;
use crate::services::reports::transmission_report::{country_area_ids, event_annotated_areas};
use crate::services::reports::utils::get_public_assets_path_env_var;
use crate::services::tasks_execution::{update, update_complete, update_fail};
use crate::services::tasks_semaphore::acquire_semaphore;
use crate::types::error::Error;
use crate::types::error::Result;
use anyhow::{anyhow, Context, Result as AnyhowResult};
use celery::error::TaskError;
use deadpool_postgres::{Client as DbClient, Transaction};
use hex;
use sequent_core::ballot::ContestEncryptionPolicy;
use sequent_core::services::{pdf, s3};
use sequent_core::types::ceremonies::TallyExecutionStatus;
use sequent_core::types::hasura::core::TallySession;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::hasura::extra::TasksExecutionStatus;
use sequent_core::util::path::get_folder_name;
use sequent_core::util::path::list_subfolders;
use sequent_core::util::temp_path::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Copies a folder's files and subfolders.
fn copy_dir(from: &Path, to: &Path) -> AnyhowResult<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}
use tempfile::tempdir;
use tracing::{info, instrument};
use velvet::config::ballot_images_config::PipeConfigBallotImages;
use velvet::pipes::pipe_name::PipeName;
use velvet::pipes::pipe_name::PipeNameOutputDir;
use voting_crypto::hash::hash_sha256;

/// A tally's ballot images. An empty `election_id` is All Posts; a
/// `country` (else the template's `report_options.country`) keeps that
/// country's areas only (TOR 6.6.3).
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(tag = "type")]
pub enum EGenerateTemplate {
    BallotImages {
        election_event_id: String,
        election_id: String,
        tally_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        country: Option<String>,
    },
    /// VVPAT, the second type of ballot images (meta#15669): the same pipe
    /// with the VVPAT template, and the same scopes.
    Vvpat {
        election_event_id: String,
        election_id: String,
        tally_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        country: Option<String>,
    },
}

impl EGenerateTemplate {
    pub fn election_event_id(&self) -> &str {
        match self {
            EGenerateTemplate::BallotImages {
                election_event_id, ..
            }
            | EGenerateTemplate::Vvpat {
                election_event_id, ..
            } => election_event_id,
        }
    }

    pub fn is_vvpat(&self) -> bool {
        matches!(self, EGenerateTemplate::Vvpat { .. })
    }
}

/// The folders a run zips: one Post's (`election__<id>`), or every Post's
/// when no Post is given (All Posts).
pub fn election_folders(step_path: &Path, election_id: &str) -> Vec<PathBuf> {
    if election_id.trim().is_empty() {
        let mut folders: Vec<PathBuf> = list_subfolders(step_path)
            .into_iter()
            .filter(|folder| {
                get_folder_name(folder).is_some_and(|name| name.starts_with("election__"))
            })
            .collect();
        folders.sort();
        folders
    } else {
        vec![step_path.join(format!("election__{election_id}"))]
    }
}

/// The area folders of a Post's output, with the path each has under it:
/// `area__<id>` (multiple contests), or `contest__<id>/area__<id>` (one
/// contest per ballot).
fn post_area_folders(post_folder: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut areas = vec![];
    for child in list_subfolders(post_folder) {
        let Some(child_name) = get_folder_name(&child) else {
            continue;
        };
        if child_name.starts_with("contest__") {
            for area in list_subfolders(&child) {
                if let Some(area_name) = get_folder_name(&area) {
                    areas.push((area, Path::new(&child_name).join(area_name)));
                }
            }
        } else {
            areas.push((child, PathBuf::from(child_name)));
        }
    }
    areas
}

/// Copies the area folders a run keeps (`keep`, by area id) of one Post's
/// output (`election_id`), or of every Post's (empty: All Posts), from
/// `step_path` into `scoped`. Returns the folder to zip and how many areas
/// it holds.
pub fn scope_area_folders(
    step_path: &Path,
    scoped: &Path,
    election_id: &str,
    keep: impl Fn(&str) -> bool,
) -> AnyhowResult<(PathBuf, usize)> {
    if fs::metadata(scoped).is_ok() {
        fs::remove_dir_all(scoped)?;
    }
    fs::create_dir_all(scoped)?;
    let mut kept = 0;
    for folder in election_folders(step_path, election_id) {
        let Some(name) = get_folder_name(&folder) else {
            continue;
        };
        for (area_folder, relative) in post_area_folders(&folder) {
            let Some(area_name) = get_folder_name(&area_folder) else {
                continue;
            };
            if !keep(area_name.trim_start_matches("area__")) {
                continue;
            }
            copy_dir(&area_folder, &scoped.join(&name).join(relative))?;
            kept += 1;
        }
    }
    let path = if election_id.trim().is_empty() {
        scoped.to_path_buf()
    } else {
        scoped.join(format!("election__{election_id}"))
    };
    fs::create_dir_all(&path)?;
    Ok((path, kept))
}

/// The Reports-tab row whose encryption a run's file follows: its Post's
/// row, else the event-wide one. All Posts follows the event-wide one, and
/// is refused when it would leave unencrypted what a Post's row encrypts.
pub fn report_row_for<'a>(
    reports: &'a [Report],
    report_type: &ReportType,
    election_id: &str,
) -> AnyhowResult<Option<&'a Report>> {
    let report_type = report_type.to_string();
    let report_type = report_type.as_str();
    let of_type = || {
        reports
            .iter()
            .filter(move |report| report.report_type == report_type)
    };
    let election_id = election_id.trim();
    let event_wide = of_type().find(|report| report.election_id.is_none());
    if !election_id.is_empty() {
        let own = of_type().find(|report| report.election_id.as_deref() == Some(election_id));
        return Ok(own.or(event_wide));
    }
    let encrypts =
        |report: &Report| report.encryption_policy == EReportEncryption::ConfiguredPassword;
    if !event_wide.is_some_and(encrypts) && of_type().any(encrypts) {
        return Err(anyhow!(
            "A Post's report encrypts its file: generate it per Post, or encrypt the election event's report too"
        ));
    }
    Ok(event_wide)
}

#[instrument(err, skip(hasura_transaction, tally_session))]
async fn create_config(
    hasura_transaction: &Transaction<'_>,
    tally_session: &TallySession,
    tally_path: &PathBuf,
    contest_encryption_policy: &ContestEncryptionPolicy,
    vvpat: bool,
) -> AnyhowResult<(String, PipeConfigBallotImages)> {
    let config_path = tally_path.join("velvet-config.json");

    if fs::metadata(&config_path).is_ok() {
        fs::remove_file(&config_path)?;
    }

    let public_asset_path = get_public_assets_path_env_var()?;

    let minio_endpoint_base = s3::get_minio_url()?;

    let ballot_images_pipe_config: PipeConfigBallotImages = if vvpat {
        build_vvpat_pipe_config(
            &tally_session,
            &hasura_transaction,
            minio_endpoint_base.clone(),
            public_asset_path.clone(),
        )
        .await?
    } else {
        build_ballot_images_pipe_config(
            &tally_session,
            &hasura_transaction,
            minio_endpoint_base.clone(),
            public_asset_path.clone(),
        )
        .await?
    };
    let pipe_config = serde_json::to_value(&ballot_images_pipe_config)?;

    let first_pipe_id = "ballot-images";

    let stages_def = {
        let mut map = HashMap::new();
        map.insert(
            "main".to_string(),
            velvet::config::Stage {
                pipeline: vec![velvet::config::PipeConfig {
                    id: first_pipe_id.to_string(),
                    pipe: match contest_encryption_policy {
                        ContestEncryptionPolicy::MULTIPLE_CONTESTS => PipeName::MCBallotImages,
                        ContestEncryptionPolicy::SINGLE_CONTEST => PipeName::BallotImages,
                    },
                    config: Some(pipe_config),
                }],
            },
        );
        map
    };

    let stages = velvet::config::Stages {
        order: vec!["main".to_string()],
        stages_def,
    };

    let velvet_config = velvet::config::Config {
        version: "0.0.0".to_string(),
        stages,
    };
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .open(&config_path)?;

    writeln!(file, "{}", serde_json::to_string(&velvet_config)?)?;
    file.flush()?;

    Ok((first_pipe_id.to_string(), ballot_images_pipe_config))
}

#[instrument(err, skip(hasura_transaction))]
pub async fn generate_template_document(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    document_id: &str,
    input: &EGenerateTemplate,
) -> AnyhowResult<()> {
    let vvpat = input.is_vvpat();
    let (election_event_id, election_id, tally_session_id, input_country) = match input.clone() {
        EGenerateTemplate::BallotImages {
            election_event_id,
            election_id,
            tally_session_id,
            country,
        }
        | EGenerateTemplate::Vvpat {
            election_event_id,
            election_id,
            tally_session_id,
            country,
        } => (election_event_id, election_id, tally_session_id, country),
    };

    let tally_session = get_tally_session_by_id(
        hasura_transaction,
        tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;
    let contest_encryption_policy = tally_session
        .configuration
        .clone()
        .unwrap_or_default()
        .get_contest_encryption_policy();

    if !tally_session.is_execution_completed
        || tally_session.execution_status != Some(TallyExecutionStatus::SUCCESS.to_string())
    {
        return Err(anyhow!("Tally session is not completed"));
    }

    let tar_gz_file = download_tally_tar_gz_to_file(
        hasura_transaction,
        tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;

    let tally_path = Arc::new(extract_archive_to_temp_dir(tar_gz_file.path(), false)?);
    drop(tar_gz_file);

    // `tally_path` removes the extracted tally when this function returns.
    let tally_path_path = tally_path.path().to_path_buf();

    let pipe_name = if contest_encryption_policy == ContestEncryptionPolicy::MULTIPLE_CONTESTS {
        PipeNameOutputDir::MCBallotImages
    } else {
        PipeNameOutputDir::BallotImages
    }
    .as_ref()
    .to_string();

    let report_type = if vvpat {
        ReportType::VVPAT
    } else {
        ReportType::BALLOT_IMAGES
    };

    let step_path = tally_path_path.join("output").join(&pipe_name);

    if fs::metadata(&step_path).is_ok() {
        fs::remove_dir_all(&step_path)?;
    }

    let (first_pipe_id, pipe_config) = create_config(
        hasura_transaction,
        &tally_session,
        &tally_path_path,
        &contest_encryption_policy,
        vvpat,
    )
    .await?;

    call_velvet(&tally_path, &first_pipe_id).await?;

    // One Post or All Posts, and one country's areas in each, as the
    // transmission report's scopes (TOR 6.6.3, meta#15669).
    let country = input_country.or_else(|| {
        pipe_config
            .report_options
            .as_ref()
            .and_then(|options| options.country.clone())
    });
    let areas = match country.as_deref() {
        Some(_) => event_annotated_areas(hasura_transaction, tenant_id, &election_event_id).await?,
        None => vec![],
    };
    let kept_areas: Option<HashSet<String>> =
        country_area_ids(country.as_deref(), &areas)?.map(|ids| ids.into_iter().collect());
    let scoped = tally_path_path
        .join("output")
        .join(format!("{pipe_name}-scoped"));
    let (election_path, kept) = scope_area_folders(&step_path, &scoped, &election_id, |area_id| {
        kept_areas
            .as_ref()
            .map_or(true, |kept_areas| kept_areas.contains(area_id))
    })?;
    if let (Some(_), 0) = (&kept_areas, kept) {
        return Err(anyhow!(
            "No area of country {} in the report's Posts",
            country.unwrap_or_default()
        ));
    }

    let output_zip_tempfile = generate_temp_file(&pipe_name, "zip")?;
    let output_zip_path = output_zip_tempfile.path();

    // clear the path
    let mut subfolders = list_subfolders(&election_path);
    if election_id.trim().is_empty() {
        subfolders = subfolders
            .iter()
            .flat_map(|post| list_subfolders(post))
            .collect();
    }
    for subfolder in subfolders {
        let entries = fs::read_dir(subfolder)?;
        for entry in entries {
            if let Ok(entry) = entry {
                let path = entry.path();
                if path.is_dir() {
                    continue;
                }
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if name.ends_with(".html") {
                    fs::remove_file(&path)?;
                }
            }
        }
    }

    compress_folder_to_zip(&election_path, output_zip_path)?;

    let event_reports =
        get_reports_by_election_event_id(hasura_transaction, tenant_id, &election_event_id).await?;
    let report = report_row_for(&event_reports, &report_type, &election_id)?.cloned();

    // Encrypt the file if needed
    let final_zipped_file = encrypt_file(
        hasura_transaction,
        tenant_id,
        &election_event_id,
        &output_zip_path.to_string_lossy(),
        report.as_ref(),
    )
    .await?;

    let (file_extension, mime_type) = if final_zipped_file.ends_with(".enc") {
        ("zip.enc", "application/octet-stream")
    } else {
        ("zip", "application/zip")
    };

    let file_size =
        get_file_size(&final_zipped_file).with_context(|| "Error obtaining file size")?;

    let kind = if vvpat { "vvpat" } else { "ballot-images" };
    let otuput_doc_name = if election_id.trim().is_empty() {
        format!("election-event-{election_event_id}-{kind}.{file_extension}")
    } else {
        format!("election-{election_id}-{kind}.{file_extension}")
    };

    let _document = upload_and_return_document(
        &hasura_transaction,
        &final_zipped_file,
        file_size,
        mime_type,
        tenant_id,
        Some(election_event_id.to_string()),
        &otuput_doc_name,
        Some(document_id.to_string()),
        false,
    )
    .await?;

    Ok(())
}

#[instrument(err)]
async fn generate_template_block(
    tenant_id: String,
    document_id: String,
    input: EGenerateTemplate,
    task_execution: Option<TasksExecution>,
    executer_username: Option<String>,
) -> AnyhowResult<()> {
    let mut db_client: DbClient = match get_hasura_pool().await.get().await {
        Ok(client) => client,
        Err(err) => {
            if let Some(ref task_exec) = task_execution {
                update_fail(task_exec, "Failed to get Hasura DB pool").await?;
            }
            return Err(anyhow!("Error getting Hasura DB pool: {}", err));
        }
    };

    let hasura_transaction = match db_client.transaction().await {
        Ok(transaction) => {
            if let Some(ref task_exec) = task_execution {
                update(
                    /* tenant_id: */ &tenant_id,
                    /* task_id: */ &task_exec.id,
                    /* status: */ TasksExecutionStatus::IN_PROGRESS,
                    /* logs: */ json!([]),
                    /* annotations: */
                    Some(document_id.clone()),
                )
                .await?;
            }
            transaction
        }
        Err(err) => {
            if let Some(ref task_exec) = task_execution {
                update_fail(task_exec, "Failed to get Hasura DB pool").await?;
            };
            return Err(anyhow!("Error starting Hasura transaction: {err}"));
        }
    };

    match generate_template_document(&hasura_transaction, &tenant_id, &document_id, &input).await {
        Ok(transaction) => Ok(transaction),
        Err(err) => {
            if let Some(ref task_exec) = task_execution {
                let err_str = format!("{:?}", err);
                update_fail(task_exec, &err_str).await?;
            };
            Err(err)
        }
    }
    .context("Error generating template document")?;

    match hasura_transaction.commit().await {
        Ok(transaction) => {
            if let Some(ref task_exec) = task_execution {
                update_complete(task_exec, Some(document_id.clone())).await?;
            }
            Ok(transaction)
        }
        Err(err) => {
            if let Some(ref task_exec) = task_execution {
                update_fail(task_exec, "Failed to commit Hasura transaction").await?;
            };
            Err(err)
        }
    }?;

    Ok(())
}

#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task]
pub async fn generate_template(
    tenant_id: String,
    document_id: String,
    input: EGenerateTemplate,
    task_execution: Option<TasksExecution>,
    executer_username: Option<String>,
) -> Result<()> {
    let _permit = acquire_semaphore().await?;
    // Spawn the task using an async block
    let handle = tokio::task::spawn_blocking({
        move || {
            tokio::runtime::Handle::current().block_on(async move {
                generate_template_block(
                    tenant_id,
                    document_id,
                    input,
                    task_execution,
                    executer_username,
                )
                .await
                .map_err(|err| anyhow!("generate_report error: {:?}", err))
            })
        }
    });

    // Await the result and handle JoinError explicitly
    match handle.await {
        Ok(inner_result) => inner_result.map_err(|err| Error::from(err.context("Task failed"))),
        Err(join_error) => Err(Error::from(anyhow!("Task panicked: {}", join_error))),
    }?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::election_config::EReportEncryption;

    fn row(
        id: &str,
        report_type: ReportType,
        election_id: Option<&str>,
        encryption_policy: EReportEncryption,
    ) -> Report {
        Report {
            id: id.into(),
            election_event_id: "event".into(),
            tenant_id: "tenant".into(),
            election_id: election_id.map(str::to_string),
            report_type: report_type.to_string(),
            template_alias: None,
            encryption_policy,
            cron_config: None,
            created_at: chrono::Utc::now(),
            permission_label: None,
            copies: None,
            output_formats: None,
        }
    }

    /// TOR 6.6.3: a run follows its Post's row, else the event-wide one;
    /// All Posts follows the event-wide one, and never writes in the clear
    /// the images a Post's row encrypts.
    #[test]
    fn a_run_follows_its_post_s_row_else_the_event_wide_one() {
        let rows = vec![
            row(
                "vvpat-all",
                ReportType::VVPAT,
                None,
                EReportEncryption::Unencrypted,
            ),
            row(
                "images-all",
                ReportType::BALLOT_IMAGES,
                None,
                EReportEncryption::Unencrypted,
            ),
            row(
                "images-tokyo",
                ReportType::BALLOT_IMAGES,
                Some("tokyo"),
                EReportEncryption::ConfiguredPassword,
            ),
        ];
        let id = |report_type: ReportType, election_id: &str| {
            report_row_for(&rows, &report_type, election_id)
                .unwrap()
                .map(|report| report.id.clone())
        };
        assert_eq!(
            id(ReportType::BALLOT_IMAGES, "tokyo").as_deref(),
            Some("images-tokyo")
        );
        assert_eq!(
            id(ReportType::BALLOT_IMAGES, "dubai").as_deref(),
            Some("images-all")
        );
        assert_eq!(id(ReportType::VVPAT, "").as_deref(), Some("vvpat-all"));
        assert_eq!(id(ReportType::VVPAT, "tokyo").as_deref(), Some("vvpat-all"));
        assert!(report_row_for(&rows, &ReportType::BALLOT_IMAGES, "").is_err());
        assert!(report_row_for(&rows[2..], &ReportType::BALLOT_IMAGES, " ").is_err());

        let encrypted_all = vec![
            row(
                "images-all",
                ReportType::BALLOT_IMAGES,
                None,
                EReportEncryption::ConfiguredPassword,
            ),
            rows[2].clone(),
        ];
        assert_eq!(
            report_row_for(&encrypted_all, &ReportType::BALLOT_IMAGES, "")
                .unwrap()
                .map(|report| report.id.as_str()),
            Some("images-all")
        );
        assert!(report_row_for(&[], &ReportType::BALLOT_IMAGES, "")
            .unwrap()
            .is_none());
    }

    /// TOR 6.6.3: ballot images and VVPAT of one Post or All Posts, and of
    /// one country's areas in each Post.
    #[test]
    fn a_run_keeps_one_post_or_all_posts_and_one_country_s_areas() {
        let dir = tempdir().unwrap();
        let step = dir.path().join("step");
        for (post, area) in [("tokyo", "jp-1"), ("tokyo", "kr-1"), ("dubai", "ae-1")] {
            let folder = step
                .join(format!("election__{post}"))
                .join(format!("area__{area}"));
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("images.pdf"), area).unwrap();
        }
        let scoped = dir.path().join("scoped");

        let (path, kept) = scope_area_folders(&step, &scoped, "", |_| true).unwrap();
        assert_eq!((path.as_path(), kept), (scoped.as_path(), 3));
        assert!(path.join("election__dubai/area__ae-1/images.pdf").is_file());

        let (path, kept) = scope_area_folders(&step, &scoped, "", |area| area == "jp-1").unwrap();
        assert_eq!(kept, 1);
        assert!(path.join("election__tokyo/area__jp-1/images.pdf").is_file());
        assert!(!path.join("election__tokyo/area__kr-1").exists());
        assert!(!path.join("election__dubai").exists());

        let (path, kept) = scope_area_folders(&step, &scoped, "tokyo", |_| true).unwrap();
        assert_eq!(path, scoped.join("election__tokyo"));
        assert_eq!(kept, 2);
        assert!(!scoped.join("election__dubai").exists());

        let (path, kept) =
            scope_area_folders(&step, &scoped, "dubai", |area| area == "jp-1").unwrap();
        assert_eq!(kept, 0);
        assert!(path.is_dir());

        // One contest per ballot: the areas are under each contest.
        let single = dir.path().join("single");
        for area in ["jp-1", "kr-1"] {
            let folder = single
                .join("election__tokyo/contest__c1")
                .join(format!("area__{area}"));
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("images.pdf"), area).unwrap();
        }
        let (path, kept) =
            scope_area_folders(&single, &scoped, "tokyo", |area| area == "kr-1").unwrap();
        assert_eq!(kept, 1);
        assert!(path.join("contest__c1/area__kr-1/images.pdf").is_file());
        assert!(!path.join("contest__c1/area__jp-1").exists());
    }

    #[test]
    fn ballot_images_take_a_country_and_old_payloads_keep_their_shape() {
        let old = serde_json::json!({
            "type": "BallotImages",
            "election_event_id": "event",
            "election_id": "tokyo",
            "tally_session_id": "tally",
        });
        let input: EGenerateTemplate = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&input).unwrap(), old);

        let input: EGenerateTemplate = serde_json::from_value(serde_json::json!({
            "type": "BallotImages",
            "election_event_id": "event",
            "election_id": "",
            "tally_session_id": "tally",
            "country": "Japan",
        }))
        .unwrap();
        assert!(!input.is_vvpat());
        assert!(matches!(
            input,
            EGenerateTemplate::BallotImages { ref country, .. } if country.as_deref() == Some("Japan")
        ));
    }
}
