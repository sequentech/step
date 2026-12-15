// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Temporary files of a lane run, ported from `scripts/e2e/journeys/scratch.py`.
//!
//! `run.sh` points `TMPDIR` and `STEP_E2E_TMP_ROOT` at one directory inside
//! the driver, so every temporary file of a library lands under it and the
//! lane guard removes it when the lane ends. Without `STEP_E2E_TMP_ROOT` the
//! root is a private directory of the process (mode 0700, unpredictable name),
//! removed by [`remove_process_root`] when the run ends.

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// The environment variable naming a lane's run root.
pub const ROOT_VARIABLE: &str = "STEP_E2E_TMP_ROOT";
/// The prefix of a run root that a lane may remove.
pub const ROOT_PREFIX: &str = "step-e2e-";
/// The run root's directory of shared executable copies.
pub const SHARED: &str = "executables";

/// The private root this process made outside a lane, if any.
static PROCESS_ROOT: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// The lane's root, or outside a lane a private root of this process.
///
/// # Errors
/// When the directory cannot be created.
pub fn run_root() -> Result<PathBuf> {
    if let Some(value) = std::env::var_os(ROOT_VARIABLE).filter(|value| !value.is_empty()) {
        let root = PathBuf::from(value);
        std::fs::create_dir_all(&root).with_context(|| format!("creating {}", root.display()))?;
        return Ok(root);
    }
    let mut process_root = PROCESS_ROOT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(root) = process_root.as_ref().filter(|root| root.is_dir()) {
        return Ok(root.clone());
    }
    // tempfile.mkdtemp(prefix="step-e2e-process-"): a fresh name, mode 0700.
    let root = tempfile::Builder::new()
        .prefix(&format!("{ROOT_PREFIX}process-"))
        .tempdir()
        .context("creating the process's temporary root")?
        .keep();
    *process_root = Some(root.clone());
    Ok(root)
}

/// Removes the private root [`run_root`] made outside a lane, as scratch.py's
/// `atexit` hook does; the runner calls it when the run ends.
pub fn remove_process_root() {
    let root = PROCESS_ROOT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    remove(root.as_deref());
}

/// The run root when `run.sh` set one up for this lane: the only root ever removed.
pub fn dedicated_root() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os(ROOT_VARIABLE).filter(|value| !value.is_empty())?);
    root.file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with(ROOT_PREFIX))
        .then_some(root)
}

/// Removes a directory tree, ignoring errors.
pub fn remove(path: Option<&Path>) {
    if let Some(path) = path {
        let _ = std::fs::remove_dir_all(path);
    }
}

/// Bytes under `path`, each hard-linked file counted once.
pub fn usage(path: &Path) -> u64 {
    let mut seen = HashSet::new();
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(metadata) = entry.path().symlink_metadata() else {
                continue;
            };
            if metadata.is_dir() {
                stack.push(entry.path());
            } else if seen.insert((metadata.dev(), metadata.ino())) {
                total = total.saturating_add(metadata.len());
            }
        }
    }
    total
}

/// Free bytes on the file system holding `path`, read with `df`.
///
/// # Errors
/// When `df` fails or prints something unexpected.
pub fn free_space(path: &Path) -> Result<u64> {
    let output = std::process::Command::new("df")
        .args(["-Pk", "--"])
        .arg(path)
        .output()
        .context("running df")?;
    if !output.status.success() {
        anyhow::bail!(
            "df {} failed: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let available = text
        .lines()
        .nth(1)
        .and_then(|line| line.split_whitespace().nth(3))
        .and_then(|kib| kib.parse::<u64>().ok())
        .with_context(|| format!("unexpected df output: {text}"))?;
    Ok(available.saturating_mul(1024))
}

/// A directory only this owner writes to, under the run root.
///
/// # Errors
/// When it cannot be created.
pub fn private_directory(prefix: &str) -> std::io::Result<PathBuf> {
    let root = run_root().map_err(std::io::Error::other)?;
    Ok(tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(root)?
        .keep())
}

/// `source` under its own name in `directory`, sharing its bytes: a hard link,
/// or across file systems a link to one shared copy per run root and digest.
///
/// # Errors
/// When neither link can be made.
pub fn link_executable(source: &Path, directory: &Path) -> std::io::Result<PathBuf> {
    let name = source
        .file_name()
        .ok_or_else(|| std::io::Error::other("no file name"))?;
    let target = directory.join(name);
    if std::fs::hard_link(source, &target).is_ok() {
        return Ok(target);
    }
    std::fs::hard_link(shared_copy(source)?, &target)?;
    Ok(target)
}

/// The SHA-256 of a file, computed once per path, size and modification time:
/// hashing the 450 MB step-cli for every session took seconds in a debug build.
fn digest(source: &Path) -> std::io::Result<String> {
    use sha2::Digest;
    use std::collections::HashMap;
    use std::io::Read;
    use std::sync::{Mutex, OnceLock};
    type Key = (PathBuf, u64, Option<std::time::SystemTime>);
    static DIGESTS: OnceLock<Mutex<HashMap<Key, String>>> = OnceLock::new();
    let metadata = std::fs::metadata(source)?;
    let key = (
        source.to_path_buf(),
        metadata.len(),
        metadata.modified().ok(),
    );
    let digests = DIGESTS.get_or_init(Mutex::default);
    if let Some(known) = digests.lock().ok().and_then(|map| map.get(&key).cloned()) {
        return Ok(known);
    }
    let mut sha = sha2::Sha256::new();
    let mut file = std::fs::File::open(source)?;
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        sha.update(&buffer[..read]);
    }
    let value = hex::encode(sha.finalize());
    if let Ok(mut map) = digests.lock() {
        map.insert(key, value.clone());
    }
    Ok(value)
}

fn shared_copy(source: &Path) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let root = run_root().map_err(std::io::Error::other)?;
    let cache = root.join(SHARED).join(digest(source)?);
    let name = source
        .file_name()
        .ok_or_else(|| std::io::Error::other("no file name"))?;
    let target = cache.join(name);
    if target.exists() {
        return Ok(target);
    }
    std::fs::create_dir_all(&cache)?;
    let lock = std::fs::File::create(cache.join(".lock"))?;
    lock.lock()?;
    if target.exists() {
        return Ok(target);
    }
    let staging = tempfile::Builder::new()
        .prefix(".staging-")
        .tempdir_in(&cache)?;
    let staged = staging.path().join(name);
    std::fs::copy(source, &staged)?;
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o555))?;
    std::fs::rename(&staged, &target)?;
    Ok(target)
}

/// Free space beside the run root and what the root holds, for a disk-full diagnosis.
pub fn space_report() -> String {
    let Ok(root) = run_root() else {
        return "no run root".into();
    };
    let free = free_space(&root).unwrap_or(0) / (1024 * 1024);
    format!(
        "{free} MiB free under {}, which holds {} MiB of temporary files",
        root.display(),
        usage(&root) / (1024 * 1024)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_counts_hard_links_once() {
        let directory = tempfile::tempdir().expect("tempdir");
        std::fs::write(directory.path().join("a"), vec![0u8; 1000]).expect("write");
        std::fs::hard_link(directory.path().join("a"), directory.path().join("b")).expect("link");
        assert_eq!(usage(directory.path()), 1000);
        assert!(free_space(directory.path()).expect("df") > 0);
    }
}
