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
use std::collections::HashMap;
use std::path::Path;
use tracing::{info, instrument};
use velvet::pipes::pipe_inputs::PREFIX_ELECTION;

pub const MC_BALLOT_IMAGES_FILE_NAME: &str = "mcballots_images";
pub const BALLOT_IMAGES_FILE_NAME: &str = "ballot_images";
pub const INITIALIZATION_REPORT_FILE_NAME: &str = "INITIALIZATION_REPORT";
pub const ELECTORAL_RESULTS_FILE_NAME: &str = "ELECTORAL_RESULTS";

/// The report types that [`get_file_report_type`] tells from a file's name.
const FILE_REPORT_TYPES: [ReportType; 3] = [
    ReportType::BALLOT_IMAGES,
    ReportType::INITIALIZATION_REPORT,
    ReportType::ELECTORAL_RESULTS,
];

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

/// The first report of `report_type` that is one of `election_ids`'s, or
/// any election's when `election_ids` is `None`.
fn find_report<'a>(
    all_reports: &'a [Report],
    report_type: &ReportType,
    election_ids: Option<&[String]>,
) -> Option<&'a Report> {
    let report_type = report_type.to_string();
    all_reports.iter().find(|report| {
        report.report_type == report_type
            && election_ids.is_none_or(|election_ids| {
                report
                    .election_id
                    .as_ref()
                    .is_some_and(|election_id| election_ids.contains(election_id))
            })
    })
}

/// The password configured for a report, if the vault holds one.
async fn read_report_password(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    report: &Report,
) -> Result<Option<String>> {
    let secret_key = get_report_secret_key(tenant_id, election_event_id, Some(report.id.clone()));
    vault::read_secret(
        hasura_transaction,
        tenant_id,
        Some(election_event_id),
        &secret_key,
    )
    .await
}

fn password_not_found() -> anyhow::Error {
    anyhow!("Encryption password not found")
}

/// The password that the documents of `report_type` are encrypted with, or
/// `None` when their report, found as [`find_report`] does, asks for none.
#[instrument(err, skip(hasura_transaction, election_ids, all_reports))]
pub async fn report_encryption_password(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_ids: Option<&[String]>,
    report_type: &ReportType,
    all_reports: &[Report],
) -> Result<Option<String>> {
    let report = find_report(all_reports, report_type, election_ids);
    info!("Report: {:?}", report);
    match report {
        Some(report) if report.encryption_policy == EReportEncryption::ConfiguredPassword => {
            read_report_password(hasura_transaction, tenant_id, election_event_id, report)
                .await?
                .map(Some)
                .ok_or_else(password_not_found)
        }
        _ => Ok(None),
    }
}

/// Which files of a tally's folder are encrypted when it is archived, and
/// with which password: those of a type whose report, for the election they
/// belong to, has a configured password.
#[derive(Default)]
pub struct TallyFileEncryption {
    /// By report type and election. `None` when the vault doesn't hold the
    /// password, which fails the archive once a file needs it.
    pub(super) passwords: HashMap<(String, String), Option<String>>,
}

impl TallyFileEncryption {
    #[instrument(err, skip_all)]
    pub async fn read(
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        election_ids: &[String],
        all_reports: &[Report],
    ) -> Result<Self> {
        let mut passwords = HashMap::new();
        for election_id in election_ids {
            for report_type in &FILE_REPORT_TYPES {
                let report = find_report(
                    all_reports,
                    report_type,
                    Some(std::slice::from_ref(election_id)),
                );
                let Some(report) = report.filter(|report| {
                    report.encryption_policy == EReportEncryption::ConfiguredPassword
                }) else {
                    continue;
                };
                let password =
                    read_report_password(hasura_transaction, tenant_id, election_event_id, report)
                        .await?;
                passwords.insert((report_type.to_string(), election_id.clone()), password);
            }
        }
        Ok(TallyFileEncryption { passwords })
    }

    /// The password that the file at `path`, below an election's folder of
    /// the tally, is encrypted with, if any.
    pub fn password_for(&self, path: &Path) -> Result<Option<&str>> {
        let report_type = match path.file_name().and_then(|name| name.to_str()) {
            Some(name) => get_file_report_type(name).context("Error getting file report type")?,
            None => None,
        };
        let election_id = path.components().find_map(|component| {
            component
                .as_os_str()
                .to_str()?
                .strip_prefix(PREFIX_ELECTION)
        });
        let (Some(report_type), Some(election_id)) = (report_type, election_id) else {
            return Ok(None);
        };
        match self
            .passwords
            .get(&(report_type.to_string(), election_id.to_string()))
        {
            Some(Some(password)) => Ok(Some(password)),
            Some(None) => Err(password_not_found()),
            None => Ok(None),
        }
    }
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
    let password = report_encryption_password(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_ids.as_deref(),
        &report_type,
        all_reports,
    )
    .await?;
    match password {
        Some(password) => {
            info!("Encrypting file: {:?}", old_path);
            encrypt_file_inner(old_path, &password)
        }
        None => Ok(old_path.to_string()),
    }
}

/// The path of the encrypted copy of `path`.
pub fn encrypted_file_path(path: &str) -> String {
    format!("{path}.enc")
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

            let encryption_password =
                read_report_password(hasura_transaction, tenant_id, election_event_id, report)
                    .await?
                    .ok_or_else(password_not_found)?;

            upload_path = encrypt_file_inner(old_path, &encryption_password)?;
        }
    }

    Ok(upload_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::consolidation::aes_256_cbc_encrypt::decrypt_file_aes_256_cbc;
    use std::fs;

    const ELECTION: &str = "00000001-0000-4000-8000-000000000001";
    const OTHER_ELECTION: &str = "00000001-0000-4000-8000-000000000002";

    fn report(id: &str, report_type: ReportType, election_id: Option<&str>) -> Report {
        Report {
            id: id.to_string(),
            election_event_id: "event".to_string(),
            tenant_id: "tenant".to_string(),
            election_id: election_id.map(str::to_string),
            report_type: report_type.to_string(),
            template_alias: None,
            encryption_policy: EReportEncryption::ConfiguredPassword,
            cron_config: None,
            created_at: Default::default(),
            permission_label: None,
            copies: None,
            output_formats: None,
        }
    }

    #[test]
    fn a_report_is_found_by_its_type_and_election() {
        let reports = [
            report("event images", ReportType::BALLOT_IMAGES, None),
            report("results", ReportType::ELECTORAL_RESULTS, Some(ELECTION)),
            report("images", ReportType::BALLOT_IMAGES, Some(ELECTION)),
            report("others", ReportType::BALLOT_IMAGES, Some(OTHER_ELECTION)),
        ];
        let found = |report_type, election_ids: Option<&[String]>| {
            find_report(&reports, &report_type, election_ids).map(|report| report.id.as_str())
        };
        let (election, other) = ([ELECTION.to_string()], [OTHER_ELECTION.to_string()]);
        let both = [OTHER_ELECTION.to_string(), ELECTION.to_string()];
        assert_eq!(found(ReportType::BALLOT_IMAGES, None), Some("event images"));
        assert_eq!(
            found(ReportType::BALLOT_IMAGES, Some(&election)),
            Some("images")
        );
        assert_eq!(
            found(ReportType::BALLOT_IMAGES, Some(&other)),
            Some("others")
        );
        assert_eq!(
            found(ReportType::BALLOT_IMAGES, Some(&both)),
            Some("images"),
            "the first one listed among the reports"
        );
        assert_eq!(found(ReportType::ELECTORAL_RESULTS, Some(&other)), None);
        assert_eq!(found(ReportType::ELECTORAL_RESULTS, Some(&[])), None);
        assert_eq!(found(ReportType::INITIALIZATION_REPORT, None), None);
    }

    fn file_encryption(password: Option<&str>) -> TallyFileEncryption {
        TallyFileEncryption {
            passwords: HashMap::from([(
                (ReportType::BALLOT_IMAGES.to_string(), ELECTION.to_string()),
                password.map(str::to_string),
            )]),
        }
    }

    #[test]
    fn a_files_password_is_that_of_its_type_and_election() {
        let file_encryption = file_encryption(Some("a password"));
        let folder = format!("output/velvet-ballot-images/election__{ELECTION}/contest__1/area__2");
        for (path, expected) in [
            (format!("{folder}/ballot_images.pdf"), Some("a password")),
            (format!("{folder}/ballot_images.html"), Some("a password")),
            (format!("{folder}/mcballots_images.pdf"), Some("a password")),
            (format!("{folder}/report-manifest.json"), None),
            (
                format!("output/velvet-ballot-images/election__{OTHER_ELECTION}/ballot_images.pdf"),
                None,
            ),
            ("ballot_images.pdf".to_string(), None),
            (String::new(), None),
        ] {
            let password = file_encryption.password_for(Path::new(&path)).unwrap();
            assert_eq!(password, expected, "{path}");
        }
        let none = TallyFileEncryption::default();
        let path = format!("{folder}/ballot_images.pdf");
        assert_eq!(none.password_for(Path::new(&path)).unwrap(), None);
    }

    #[test]
    fn a_missing_password_is_an_error_only_for_the_files_that_need_it() {
        let file_encryption = file_encryption(None);
        let folder = format!("output/velvet-ballot-images/election__{ELECTION}");
        let other = file_encryption.password_for(Path::new(&format!("{folder}/report.html")));
        assert_eq!(other.unwrap(), None);
        let error = file_encryption
            .password_for(Path::new(&format!("{folder}/ballot_images.html")))
            .unwrap_err();
        assert_eq!(error.to_string(), "Encryption password not found");
    }

    #[test]
    fn an_encrypted_file_replaces_the_original() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("report.zip");
        fs::write(&path, "the report").unwrap();
        let path = path.to_string_lossy().to_string();
        let encrypted = encrypt_file_inner(&path, "a password").unwrap();
        assert_eq!(encrypted, format!("{path}.enc"));
        assert!(!Path::new(&path).exists());
        decrypt_file_aes_256_cbc(&encrypted, &path, "a password").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "the report");

        assert!(encrypt_file_inner("/missing/report.zip", "a password").is_err());
    }
}
