// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::reports::{Report, ReportType};
use crate::services::consolidation::aes_256_cbc_encrypt::encrypt_file_aes_256_cbc;
use crate::services::reports::template_renderer::EReportEncryption;
use crate::services::reports_vault::get_report_secret_key;
use crate::services::vault;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use regex::Regex;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use tempfile::TempPath;
use tracing::{info, instrument};
use walkdir::WalkDir;

pub const MC_BALLOT_IMAGES_FILE_NAME: &str = "mcballots_images";
pub const BALLOT_IMAGES_FILE_NAME: &str = "ballot_images";
pub const INITIALIZATION_REPORT_FILE_NAME: &str = "INITIALIZATION_REPORT";
pub const ELECTORAL_RESULTS_FILE_NAME: &str = "ELECTORAL_RESULTS";

#[instrument(err, skip_all)]
pub fn get_file_report_type(file_name: &str) -> Result<Option<ReportType>> {
    if file_name.contains(MC_BALLOT_IMAGES_FILE_NAME) || file_name.contains(BALLOT_IMAGES_FILE_NAME)
    {
        Ok(Some(ReportType::BALLOT_IMAGES))
    } else if file_name.contains(INITIALIZATION_REPORT_FILE_NAME) {
        Ok(Some(ReportType::INITIALIZATION_REPORT))
    } else if file_name.contains(ELECTORAL_RESULTS_FILE_NAME) {
        Ok(Some(ReportType::ELECTORAL_RESULTS))
    } else {
        Ok(None)
    }
}

// returns a map from the report id to the secret password
#[instrument(err, skip_all)]
pub async fn traversal_find_secrets_for_files(
    hasura_transaction: &Transaction<'_>,
    folder_path: &Path,
    tenant_id: &str,
    election_event_id: &str,
    all_reports: &Vec<Report>,
) -> Result<HashMap<String, String>> {
    let mut report_secrets_map: HashMap<String, String> = HashMap::new();

    if !folder_path.is_dir() {
        return Err(anyhow!("The provided path is not a directory"));
    }

    let entries = WalkDir::new(folder_path).into_iter().filter_map(|e| e.ok());
    let election_id_regex =
        Regex::new(r"election__[a-zA-Z0-9\s\-\_]*__([0-9a-fA-F\-]{36})").unwrap();

    for entry in entries {
        let path = entry.path();

        if path.is_file() {
            if let Some(file_name) = path.file_name().and_then(|name| name.to_str()) {
                let report_type =
                    get_file_report_type(file_name).context("Error getting file report type")?;

                if let Some(report_type) = report_type {
                    // Use the regex to extract the election_id
                    let election_ids = election_ids_in_path(&election_id_regex, path);
                    let report = all_reports
                        .iter()
                        .find(|report| {
                            report.report_type == report_type.to_string() && {
                                if let Some(election_id) = &report.election_id {
                                    election_ids.contains(&election_id)
                                } else {
                                    false
                                }
                            }
                        })
                        .cloned();

                    if let Some(report) = report {
                        if report.encryption_policy == EReportEncryption::ConfiguredPassword {
                            let secret_key = get_report_secret_key(
                                tenant_id,
                                election_event_id,
                                Some(report.id.clone()),
                            );

                            let encryption_password = vault::read_secret(
                                hasura_transaction,
                                tenant_id,
                                Some(election_event_id),
                                &secret_key,
                            )
                            .await?
                            .ok_or_else(|| anyhow!("Encryption password not found"))?;

                            report_secrets_map.insert(report.id.clone(), encryption_password);
                        }
                    }
                }
            }
        }
    }

    Ok(report_secrets_map)
}

/// Election ids named by `election__<name>__<id>` folders in a renamed path.
fn election_ids_in_path(election_id_regex: &Regex, path: &Path) -> Vec<String> {
    path.to_string_lossy()
        .lines()
        .filter_map(|line| {
            election_id_regex
                .captures(line)
                .and_then(|cap| cap.get(1).map(|m| m.as_str().to_string()))
        })
        .collect()
}

fn renamed_election_id_regex() -> Regex {
    Regex::new(r"election__[a-zA-Z0-9\s\-\_]*__([0-9a-fA-F\-]{36})").unwrap()
}

/// The first report of `report_type` that applies to one of `election_ids`,
/// or to any election when `election_ids` is `None`.
pub fn find_report_for_encryption<'a>(
    all_reports: &'a [Report],
    report_type: &ReportType,
    election_ids: Option<&[String]>,
) -> Option<&'a Report> {
    let report_type = report_type.to_string();
    all_reports.iter().find(|report| {
        report.report_type == report_type
            && match election_ids {
                Some(election_ids) => report
                    .election_id
                    .as_ref()
                    .is_some_and(|election_id| election_ids.contains(election_id)),
                None => true,
            }
    })
}

/// Decides, for the files of a renamed tally folder, which ones are
/// encrypted and with which password, as [`traversal_encrypt_files`] does.
pub struct RenamedFileEncryption<'a> {
    report_secrets_map: &'a HashMap<String, String>,
    all_reports: &'a [Report],
    election_id_regex: Regex,
}

impl<'a> RenamedFileEncryption<'a> {
    pub fn new(report_secrets_map: &'a HashMap<String, String>, all_reports: &'a [Report]) -> Self {
        RenamedFileEncryption {
            report_secrets_map,
            all_reports,
            election_id_regex: renamed_election_id_regex(),
        }
    }

    /// The password to encrypt the file at `renamed_path` with, if any. The
    /// encrypted file is named `<file name>.enc`.
    pub fn password_for(&self, renamed_path: &Path) -> Result<Option<String>> {
        let Some(file_name) = renamed_path.file_name().and_then(|name| name.to_str()) else {
            return Ok(None);
        };
        let Some(report_type) =
            get_file_report_type(file_name).context("Error getting file report type")?
        else {
            return Ok(None);
        };
        let election_ids = election_ids_in_path(&self.election_id_regex, renamed_path);
        let Some(report) =
            find_report_for_encryption(self.all_reports, &report_type, Some(&election_ids))
        else {
            return Ok(None);
        };
        if report.encryption_policy != EReportEncryption::ConfiguredPassword {
            return Ok(None);
        }
        self.report_secrets_map
            .get(&report.id)
            .cloned()
            .map(Some)
            .ok_or_else(|| anyhow!("Encryption password not found"))
    }
}

/// The name of the encrypted copy of `path`.
pub fn encrypted_file_path(path: &str) -> String {
    format!("{}.enc", path)
}

/// Encrypts all eligible files in a directory
#[instrument(err, skip_all)]
pub async fn traversal_encrypt_files(
    report_secrets_map: HashMap<String, String>,
    folder_path: &Path,
    all_reports: &Vec<Report>,
) -> Result<()> {
    if !folder_path.is_dir() {
        return Err(anyhow!("The provided path is not a directory"));
    }

    let encryption = RenamedFileEncryption::new(&report_secrets_map, all_reports);
    for entry in WalkDir::new(folder_path).into_iter().filter_map(|e| e.ok()) {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if let Some(encryption_password) = encryption.password_for(path)? {
            encrypt_file_inner(&path.to_string_lossy(), &encryption_password)?;
        }
    }

    Ok(())
}

/// The password that [`encrypt_directory_contents_sql`] encrypts a file of
/// `report_type` with, or None when the report doesn't ask for encryption.
#[instrument(err, skip(hasura_transaction, election_ids, all_reports))]
pub async fn report_encryption_password(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_ids: Option<&[String]>,
    report_type: &ReportType,
    all_reports: &[Report],
) -> Result<Option<String>> {
    let report = find_report_for_encryption(all_reports, report_type, election_ids);
    info!("Report: {:?}", report);
    let Some(report) = report else {
        return Ok(None);
    };
    if report.encryption_policy != EReportEncryption::ConfiguredPassword {
        return Ok(None);
    }
    let secret_key = get_report_secret_key(tenant_id, election_event_id, Some(report.id.clone()));
    let encryption_password = vault::read_secret(
        hasura_transaction,
        tenant_id,
        Some(election_event_id),
        &secret_key,
    )
    .await?
    .ok_or_else(|| anyhow!("Encryption password not found"))?;
    Ok(Some(encryption_password))
}

#[instrument(err, skip(hasura_transaction, election_ids, all_reports, old_path))]
pub async fn encrypt_directory_contents_sql(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_ids: Option<Vec<String>>,
    report_type: ReportType,
    old_path: &str,
    all_reports: &Vec<Report>,
) -> Result<String> {
    match report_encryption_password(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_ids.as_deref(),
        &report_type,
        all_reports,
    )
    .await?
    {
        Some(encryption_password) => {
            info!("Encrypting file: {:?}", old_path);
            encrypt_file_inner(old_path, &encryption_password)
        }
        None => Ok(old_path.to_string()),
    }
}

#[instrument(err, skip(report_secrets_map, election_ids, all_reports, old_path))]
pub async fn encrypt_directory_contents(
    report_secrets_map: &HashMap<String, String>,
    election_ids: Option<Vec<String>>,
    report_type: ReportType,
    old_path: &str,
    all_reports: &Vec<Report>,
) -> Result<String> {
    let report = find_report_for_encryption(all_reports, &report_type, election_ids.as_deref());

    info!("Report: {:?}", report);

    let upload_path = if let Some(report) = report {
        if report.encryption_policy == EReportEncryption::ConfiguredPassword {
            let encryption_password = report_secrets_map
                .get(&report.id)
                .cloned()
                .ok_or_else(|| anyhow!("Encryption password not found"))?;

            let new_path = encrypt_file_inner(old_path, &encryption_password)?;

            new_path
        } else {
            old_path.to_string()
        }
    } else {
        old_path.to_string()
    };

    Ok(upload_path)
}

#[instrument(err, skip_all)]
pub fn encrypt_file_inner(old_path: &str, encryption_password: &str) -> Result<String> {
    let new_path = encrypted_file_path(old_path);

    encrypt_file_aes_256_cbc(old_path, &new_path, encryption_password)
        .map_err(|err| anyhow!("Error encrypting file: {err:?}"))?;

    std::fs::remove_file(old_path)
        .map_err(|err| anyhow!("Error removing original file: {err:?}"))?;

    return Ok(new_path);
}

/// Encrypts `path` into a new temporary file, removed when the returned
/// path is dropped, and leaves `path` as it is.
#[instrument(err, skip_all)]
pub fn encrypt_file_to_temp(path: &str, encryption_password: &str) -> Result<TempPath> {
    let encrypted = tempfile::Builder::new()
        .prefix("encrypted-")
        .tempfile()
        .context("Error creating a temporary file for an encrypted copy")?
        .into_temp_path();
    encrypt_file_aes_256_cbc(path, &encrypted.to_string_lossy(), encryption_password)
        .map_err(|err| anyhow!("Error encrypting file: {err:?}"))?;
    Ok(encrypted)
}

#[instrument(err, skip_all)]
pub async fn encrypt_file(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    old_path: &str,
    report: Option<&Report>,
) -> Result<String> {
    let mut upload_path = old_path.to_string();
    if let Some(report) = report {
        if report.encryption_policy == EReportEncryption::ConfiguredPassword {
            info!("Encrypting file: {:?}", old_path);

            let secret_key =
                get_report_secret_key(tenant_id, election_event_id, Some(report.id.clone()));

            let encryption_password = vault::read_secret(
                hasura_transaction,
                tenant_id,
                Some(election_event_id),
                &secret_key,
            )
            .await?
            .ok_or_else(|| anyhow!("Encryption password not found"))?;

            upload_path = encrypt_file_inner(old_path, &encryption_password)?;
        }
    }

    Ok(upload_path)
}
