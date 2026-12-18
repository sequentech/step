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

/// Magic that starts a salted `openssl enc` file, followed by the salt.
const OPENSSL_SALTED_MAGIC: &[u8; 8] = b"Salted__";
const OPENSSL_SALT_LEN: usize = 8;
const AES_BLOCK_LEN: usize = 16;

/// Size of `plain_len` bytes encrypted by [`encrypt_openssl_aes_256_cbc`] or
/// by `openssl enc -aes-256-cbc -md md5`: the salt header and the PKCS#7
/// padded ciphertext, always at least one byte of padding.
pub fn openssl_aes_256_cbc_size(plain_len: u64) -> u64 {
    let header = (OPENSSL_SALTED_MAGIC.len() + OPENSSL_SALT_LEN) as u64;
    let block = AES_BLOCK_LEN as u64;
    header + (plain_len / block + 1) * block
}

/// `plain` encrypted as `openssl enc -aes-256-cbc -e -md md5 -pass
/// pass:<password> -S <salt>` writes it: `Salted__`, the salt, and
/// AES-256-CBC with PKCS#7 padding, the key and IV derived from the password
/// and salt by `EVP_BytesToKey` with MD5 and one iteration. Readable by
/// [`decrypt_file_aes_256_cbc`](crate::services::consolidation::aes_256_cbc_encrypt::decrypt_file_aes_256_cbc).
pub fn encrypt_openssl_aes_256_cbc_with_salt(
    plain: &[u8],
    password: &str,
    salt: [u8; OPENSSL_SALT_LEN],
) -> Vec<u8> {
    use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
    use md5::{Digest, Md5};

    // EVP_BytesToKey: D_i = MD5(D_(i-1) || password || salt), key || iv
    // taken from D_1 || D_2 || D_3.
    let mut derived = Vec::with_capacity(48);
    let mut previous: Vec<u8> = vec![];
    while derived.len() < 48 {
        let mut hasher = Md5::new();
        hasher.update(&previous);
        hasher.update(password.as_bytes());
        hasher.update(salt);
        previous = hasher.finalize().to_vec();
        derived.extend_from_slice(&previous);
    }
    let (key, iv) = (&derived[..32], &derived[32..48]);

    let header_len = OPENSSL_SALTED_MAGIC.len() + OPENSSL_SALT_LEN;
    let mut out = vec![0u8; openssl_aes_256_cbc_size(plain.len() as u64) as usize];
    out[..OPENSSL_SALTED_MAGIC.len()].copy_from_slice(OPENSSL_SALTED_MAGIC);
    out[OPENSSL_SALTED_MAGIC.len()..header_len].copy_from_slice(&salt);
    let encrypted_len = cbc::Encryptor::<aes::Aes256>::new(key.into(), iv.into())
        .encrypt_padded_b2b_mut::<Pkcs7>(plain, &mut out[header_len..])
        .map(|encrypted| encrypted.len())
        .expect("the output fits the padded message");
    debug_assert_eq!(header_len + encrypted_len, out.len());
    out
}

/// `plain` encrypted as [`encrypt_file_aes_256_cbc`] encrypts a file, with
/// a random salt, without starting a process.
pub fn encrypt_openssl_aes_256_cbc(plain: &[u8], password: &str) -> Vec<u8> {
    use rand::Rng;
    let mut salt = [0u8; OPENSSL_SALT_LEN];
    rand::rng().fill(&mut salt);
    encrypt_openssl_aes_256_cbc_with_salt(plain, password, salt)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::consolidation::aes_256_cbc_encrypt::decrypt_file_aes_256_cbc;
    use std::process::Command;

    const PASSWORD: &str = "pa$$ word:with \"quotes\" and ünïcode";
    const SALT: [u8; 8] = [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef];
    const SIZES: [usize; 8] = [0, 1, 15, 16, 17, 31, 4096, 100_003];

    fn plain(len: usize) -> Vec<u8> {
        (0..len).map(|index| (index * 31 % 251) as u8).collect()
    }

    #[test]
    fn in_process_encryption_writes_the_bytes_openssl_writes_with_the_same_salt() {
        let folder = tempfile::tempdir().unwrap();
        for len in SIZES {
            let input = folder.path().join(format!("plain-{len}"));
            let output = folder.path().join(format!("openssl-{len}"));
            fs::write(&input, plain(len)).unwrap();
            let status = Command::new("openssl")
                .args(["enc", "-aes-256-cbc", "-e", "-in"])
                .arg(&input)
                .arg("-out")
                .arg(&output)
                .arg("-pass")
                .arg(format!("pass:{PASSWORD}"))
                .args(["-md", "md5", "-S", "0123456789abcdef"])
                .output()
                .unwrap();
            assert!(status.status.success(), "{status:?}");
            let mut expected = fs::read(&output).unwrap();
            // OpenSSL 3 leaves out the salt header when the salt is given
            // with -S; it writes it when it draws the salt, as the existing
            // encryption does.
            if !expected.starts_with(OPENSSL_SALTED_MAGIC) {
                expected = [OPENSSL_SALTED_MAGIC.as_slice(), &SALT, &expected].concat();
            }
            assert_eq!(
                encrypt_openssl_aes_256_cbc_with_salt(&plain(len), PASSWORD, SALT),
                expected,
                "{len} bytes"
            );
            assert_eq!(
                openssl_aes_256_cbc_size(len as u64),
                expected.len() as u64,
                "{len} bytes"
            );
        }
    }

    #[test]
    fn in_process_encryption_is_read_by_the_existing_decryption() {
        let folder = tempfile::tempdir().unwrap();
        for len in SIZES {
            let encrypted = folder.path().join(format!("encrypted-{len}"));
            let decrypted = folder.path().join(format!("decrypted-{len}"));
            let bytes = encrypt_openssl_aes_256_cbc(&plain(len), PASSWORD);
            assert_eq!(bytes.len() as u64, openssl_aes_256_cbc_size(len as u64));
            fs::write(&encrypted, bytes).unwrap();
            decrypt_file_aes_256_cbc(
                &encrypted.to_string_lossy(),
                &decrypted.to_string_lossy(),
                PASSWORD,
            )
            .unwrap();
            assert_eq!(fs::read(&decrypted).unwrap(), plain(len), "{len} bytes");
        }
    }

    #[test]
    fn the_size_of_a_file_encrypted_by_openssl_is_predicted() {
        let folder = tempfile::tempdir().unwrap();
        for len in SIZES {
            let input = folder.path().join(format!("plain-{len}"));
            fs::write(&input, plain(len)).unwrap();
            let encrypted = encrypt_file_to_temp(&input.to_string_lossy(), PASSWORD).unwrap();
            assert_eq!(
                fs::metadata(&encrypted).unwrap().len(),
                openssl_aes_256_cbc_size(len as u64)
            );
        }
    }

    #[test]
    fn each_encryption_has_a_new_salt() {
        let first = encrypt_openssl_aes_256_cbc(b"same", PASSWORD);
        let second = encrypt_openssl_aes_256_cbc(b"same", PASSWORD);
        assert_eq!(&first[..8], b"Salted__");
        assert_ne!(first[8..16], second[8..16]);
    }
}
