// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The bytes stored for a file: its own, or those of an encrypted copy. The
//! file itself is only read, so that a folder can be archived meanwhile.

use crate::services::consolidation::aes_256_cbc_encrypt::encrypt_file_aes_256_cbc;
use crate::services::consolidation::sealing::openssl_enc_encrypt;
use anyhow::{Context, Result};
use sequent_core::election_config::manifest::sha256_hex;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use tempfile::TempPath;
use voting_crypto::hash::hash_sha256_file;

/// Files up to this size are read, and encrypted, in memory. Larger ones
/// stay on disk, where `openssl` encrypts them into a temporary file.
pub const IN_MEMORY_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum FileContent {
    InMemory(Vec<u8>),
    OnDisk {
        path: PathBuf,
        /// The file at `path` when it is a temporary one: it is removed with
        /// the content.
        temporary: Option<TempPath>,
    },
}

impl From<TempPath> for FileContent {
    fn from(file: TempPath) -> Self {
        FileContent::OnDisk {
            path: file.to_path_buf(),
            temporary: Some(file),
        }
    }
}

impl FileContent {
    /// The content of the file at `path`, encrypted as `openssl enc
    /// -aes-256-cbc -md md5` does when there is a password.
    pub fn read(path: &Path, password: Option<&str>) -> Result<Self> {
        let size = fs::metadata(path)
            .with_context(|| format!("Error reading {}", path.display()))?
            .len();
        if size > IN_MEMORY_BYTES {
            return match password {
                Some(password) => encrypted_copy(path, password).map(FileContent::from),
                None => Ok(FileContent::OnDisk {
                    path: path.to_path_buf(),
                    temporary: None,
                }),
            };
        }
        let plain = fs::read(path).with_context(|| format!("Error reading {}", path.display()))?;
        match password {
            Some(password) => openssl_enc_encrypt(password.as_bytes(), &plain)
                .with_context(|| format!("Error encrypting {}", path.display()))
                .map(FileContent::InMemory),
            None => Ok(FileContent::InMemory(plain)),
        }
    }

    pub fn size(&self) -> Result<u64> {
        match self {
            FileContent::InMemory(bytes) => Ok(bytes.len() as u64),
            FileContent::OnDisk { path, .. } => Ok(fs::metadata(path)
                .with_context(|| format!("Error reading {}", path.display()))?
                .len()),
        }
    }

    /// The SHA-256 in hexadecimal, as hash manifests list it.
    pub fn sha256(&self) -> Result<String> {
        match self {
            FileContent::InMemory(bytes) => Ok(sha256_hex(bytes)),
            FileContent::OnDisk { path, .. } => Ok(hex::encode(hash_sha256_file(path)?)),
        }
    }

    pub fn reader(&self) -> Result<Box<dyn Read + '_>> {
        match self {
            FileContent::InMemory(bytes) => Ok(Box::new(bytes.as_slice())),
            FileContent::OnDisk { path, .. } => {
                Ok(Box::new(File::open(path).with_context(|| {
                    format!("Error reading {}", path.display())
                })?))
            }
        }
    }
}

fn encrypted_copy(path: &Path, password: &str) -> Result<TempPath> {
    let encrypted = tempfile::Builder::new()
        .prefix("encrypted-")
        .tempfile()
        .context("Error creating a temporary file for an encrypted copy")?
        .into_temp_path();
    encrypt_file_aes_256_cbc(
        &path.to_string_lossy(),
        &encrypted.to_string_lossy(),
        password,
    )
    .with_context(|| format!("Error encrypting {}", path.display()))?;
    Ok(encrypted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::consolidation::aes_256_cbc_encrypt::decrypt_file_aes_256_cbc;

    const PASSWORD: &str = "pa$$ word:with \"quotes\" and ünïcode";

    fn bytes(content: &FileContent) -> Vec<u8> {
        let mut bytes = vec![];
        content.reader().unwrap().read_to_end(&mut bytes).unwrap();
        bytes
    }

    fn decrypted(content: &FileContent) -> Vec<u8> {
        let folder = tempfile::tempdir().unwrap();
        let (encrypted, plain) = (folder.path().join("encrypted"), folder.path().join("plain"));
        fs::write(&encrypted, bytes(content)).unwrap();
        decrypt_file_aes_256_cbc(
            &encrypted.to_string_lossy(),
            &plain.to_string_lossy(),
            PASSWORD,
        )
        .unwrap();
        fs::read(plain).unwrap()
    }

    /// A file of `size` bytes, sparse so that large ones cost nothing.
    fn file_of(folder: &Path, size: u64) -> PathBuf {
        let path = folder.join(format!("file-{size}"));
        let mut file = File::create(&path).unwrap();
        std::io::Write::write_all(&mut file, &b"content"[..size.min(7) as usize]).unwrap();
        file.set_len(size).unwrap();
        path
    }

    #[test]
    fn a_file_is_held_in_memory_up_to_the_limit_and_left_on_disk_above_it() {
        let folder = tempfile::tempdir().unwrap();
        for size in [0, 7, IN_MEMORY_BYTES, IN_MEMORY_BYTES + 1] {
            let path = file_of(folder.path(), size);
            let plain = fs::read(&path).unwrap();

            let content = FileContent::read(&path, None).unwrap();
            assert_eq!(
                matches!(content, FileContent::InMemory(_)),
                size <= IN_MEMORY_BYTES
            );
            assert_eq!(content.size().unwrap(), size);
            assert_eq!(content.sha256().unwrap(), sha256_hex(&plain));
            assert!(bytes(&content) == plain);
            drop(content);

            let encrypted = FileContent::read(&path, Some(PASSWORD)).unwrap();
            assert_eq!(
                matches!(encrypted, FileContent::InMemory(_)),
                size <= IN_MEMORY_BYTES
            );
            assert_eq!(encrypted.size().unwrap(), bytes(&encrypted).len() as u64);
            assert_eq!(encrypted.sha256().unwrap(), sha256_hex(&bytes(&encrypted)));
            assert!(decrypted(&encrypted) == plain);
            drop(encrypted);

            assert!(fs::read(&path).unwrap() == plain, "the file is only read");
        }
    }

    #[test]
    fn a_temporary_copy_is_removed_with_its_content() {
        let folder = tempfile::tempdir().unwrap();
        let path = file_of(folder.path(), IN_MEMORY_BYTES + 1);
        let content = FileContent::read(&path, Some(PASSWORD)).unwrap();
        let FileContent::OnDisk { path: copy, .. } = &content else {
            panic!("a large file is encrypted on disk");
        };
        let copy = copy.clone();
        assert!(copy.is_file());
        drop(content);
        assert!(!copy.exists());
        assert!(path.is_file());
    }

    #[test]
    fn each_encrypted_copy_has_a_salt_of_its_own() {
        let folder = tempfile::tempdir().unwrap();
        let path = file_of(folder.path(), 7);
        let copy = || bytes(&FileContent::read(&path, Some(PASSWORD)).unwrap());
        assert_ne!(copy(), copy());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_an_error_that_names_it() {
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("missing.json");
        let error = FileContent::read(&missing, None).unwrap_err();
        assert!(error.to_string().contains("missing.json"), "{error:#}");

        let gone = file_of(folder.path(), IN_MEMORY_BYTES + 1);
        let content = FileContent::read(&gone, None).unwrap();
        fs::remove_file(&gone).unwrap();
        assert!(content.size().is_err());
        assert!(content.sha256().is_err());
        assert!(content.reader().is_err());
    }
}
