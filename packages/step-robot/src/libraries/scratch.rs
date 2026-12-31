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
        .permissions(private())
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
    dedicated(std::env::var_os(ROOT_VARIABLE))
}

fn dedicated(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let root = PathBuf::from(value.filter(|value| !value.is_empty())?);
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

/// `tempfile.mkdtemp`'s mode: tempfile's directories otherwise take the umask's 0755.
fn private() -> std::fs::Permissions {
    use std::os::unix::fs::PermissionsExt;
    std::fs::Permissions::from_mode(0o700)
}

/// A directory only this owner can read or write, under the run root.
///
/// # Errors
/// When it cannot be created.
pub fn private_directory(prefix: &str) -> std::io::Result<PathBuf> {
    let root = run_root().map_err(std::io::Error::other)?;
    Ok(tempfile::Builder::new()
        .prefix(prefix)
        .permissions(private())
        .tempdir_in(root)?
        .keep())
}

/// `source` under its own name in `directory`, sharing its bytes: a hard link,
/// or across file systems a link to one shared copy per run root and digest.
///
/// # Errors
/// When neither link can be made.
pub fn link_executable(source: &Path, directory: &Path) -> std::io::Result<PathBuf> {
    link_with(source, directory, |from, to| std::fs::hard_link(from, to))
}

fn link_with(
    source: &Path,
    directory: &Path,
    link: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<PathBuf> {
    let name = source
        .file_name()
        .ok_or_else(|| std::io::Error::other("no file name"))?;
    let target = directory.join(name);
    if link(source, &target).is_ok() {
        return Ok(target);
    }
    link(&shared_copy(source)?, &target)?;
    Ok(target)
}

/// The SHA-256 of a file, computed once per path, inode, size, modification
/// and change time: hashing the 450 MB step-cli for every session took seconds
/// in a debug build. The change time, which no one can set back, tells a
/// rewrite that kept the size and modification time from the file hashed before,
/// but only once its clock has moved on: Linux stamps it from a clock that
/// advances once a tick (4 ms at 250 Hz), and some file systems keep whole
/// seconds. A file changed less than [`SETTLED`] before it was hashed could be
/// rewritten with the same change time, so its digest is not kept.
fn digest(source: &Path) -> std::io::Result<String> {
    use sha2::Digest;
    use std::collections::HashMap;
    use std::io::Read;
    use std::sync::{Mutex, OnceLock};
    type Key = (PathBuf, u64, u64, Option<std::time::SystemTime>, (i64, i64));
    static DIGESTS: OnceLock<Mutex<HashMap<Key, String>>> = OnceLock::new();
    let metadata = std::fs::metadata(source)?;
    let key = (
        source.to_path_buf(),
        metadata.ino(),
        metadata.len(),
        metadata.modified().ok(),
        (metadata.ctime(), metadata.ctime_nsec()),
    );
    let digests = DIGESTS.get_or_init(Mutex::default);
    if let Some(known) = digests.lock().ok().and_then(|map| map.get(&key).cloned()) {
        return Ok(known);
    }
    let hashed_at = std::time::SystemTime::now();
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
    if settled(key.4, hashed_at) {
        if let Ok(mut map) = digests.lock() {
            map.insert(key, value.clone());
        }
    }
    Ok(value)
}

/// How long before hashing a file must have last changed for its change time
/// to tell any later rewrite apart: more than a clock tick or a whole-second stamp.
const SETTLED: std::time::Duration = std::time::Duration::from_secs(1);

/// Whether a change time of `(seconds, nanoseconds)` lies [`SETTLED`] before `hashed_at`.
fn settled((seconds, nanoseconds): (i64, i64), hashed_at: std::time::SystemTime) -> bool {
    let (Ok(seconds), Ok(nanoseconds)) = (u64::try_from(seconds), u32::try_from(nanoseconds))
    else {
        return false;
    };
    let changed = std::time::UNIX_EPOCH + std::time::Duration::new(seconds, nanoseconds);
    changed
        .checked_add(SETTLED)
        .is_some_and(|settled| settled <= hashed_at)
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
        .permissions(private())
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
    use crate::test_support::{is_child, step_cli_lane};
    use std::ffi::OsStr;

    #[test]
    fn usage_counts_hard_links_once() {
        let directory = tempfile::tempdir().expect("tempdir");
        std::fs::write(directory.path().join("a"), vec![0u8; 1000]).expect("write");
        std::fs::hard_link(directory.path().join("a"), directory.path().join("b")).expect("link");
        assert_eq!(usage(directory.path()), 1000);
        assert!(free_space(directory.path()).expect("df") > 0);
    }

    // Ported from ScratchTests in scripts/e2e/test_robot.py. Each runs in a child
    // process with a lane's environment (see step_cli_lane).

    /// The lane's run root and the step-cli it links.
    fn lane(test: &str) -> Option<(PathBuf, PathBuf)> {
        let directory = step_cli_lane(module_path!(), test, &[])?;
        Some((
            directory.join("step-e2e-core"),
            directory.join("bin").join("step-cli"),
        ))
    }

    fn inode(path: &Path) -> u64 {
        std::fs::metadata(path).expect("metadata").ino()
    }

    #[test]
    fn sessions_share_the_executable_instead_of_copying_it() {
        let Some((root, binary)) = lane("sessions_share_the_executable_instead_of_copying_it")
        else {
            return;
        };
        let sessions: Vec<PathBuf> = (0..3)
            .map(|_| private_directory("step-cli-").expect("session"))
            .collect();
        let links: Vec<PathBuf> = sessions
            .iter()
            .map(|session| link_executable(&binary, session).expect("link"))
            .collect();
        assert!(sessions
            .iter()
            .all(|session| session.parent() == Some(root.as_path())));
        let inodes: HashSet<u64> = links.iter().map(|link| inode(link)).collect();
        assert_eq!(inodes.len(), 1);
        let size = std::fs::metadata(&binary).expect("binary").len();
        assert!(usage(&root) < 2 * size);
    }

    #[test]
    fn a_link_across_file_systems_reuses_one_shared_copy() {
        let Some((root, binary)) = lane("a_link_across_file_systems_reuses_one_shared_copy") else {
            return;
        };
        let refuse_the_bin_mount = |from: &Path, to: &Path| {
            if from == binary {
                Err(std::io::Error::from_raw_os_error(18))
            } else {
                std::fs::hard_link(from, to)
            }
        };
        let sessions: Vec<PathBuf> = (0..2)
            .map(|_| private_directory("step-cli-").expect("session"))
            .collect();
        let first = link_with(&binary, &sessions[0], refuse_the_bin_mount).expect("first");
        let second = link_with(&binary, &sessions[1], refuse_the_bin_mount).expect("second");
        assert_eq!(inode(&first), inode(&second));
        let mut copies = Vec::new();
        let mut stack = vec![root.join(SHARED)];
        while let Some(directory) = stack.pop() {
            for entry in std::fs::read_dir(&directory).expect("read").flatten() {
                if entry.path().is_dir() {
                    stack.push(entry.path());
                } else if entry.file_name() == "step-cli" {
                    copies.push(entry.path());
                }
            }
        }
        assert_eq!(copies.len(), 1, "{copies:?}");
        assert_eq!(
            std::fs::read(&first).expect("first"),
            std::fs::read(&binary).expect("binary")
        );
    }

    #[test]
    fn two_builds_of_equal_size_and_time_get_their_own_copies() {
        let Some((root, binary)) = lane("two_builds_of_equal_size_and_time_get_their_own_copies")
        else {
            return;
        };
        let other = root.parent().expect("lane").join("other").join("step-cli");
        std::fs::create_dir(other.parent().expect("other")).expect("other");
        let mut bytes = b"\x7fELF".to_vec();
        bytes.extend([b'1'; 4096]);
        std::fs::write(&other, &bytes).expect("other");
        let stamp = std::fs::metadata(&binary)
            .expect("binary")
            .modified()
            .expect("time");
        let set_time = |path: &Path| {
            std::fs::File::options()
                .write(true)
                .open(path)
                .expect("open")
                .set_times(
                    std::fs::FileTimes::new()
                        .set_accessed(stamp)
                        .set_modified(stamp),
                )
                .expect("times");
        };
        set_time(&other);
        let (a, b) = (
            std::fs::metadata(&binary).expect("binary"),
            std::fs::metadata(&other).expect("other"),
        );
        assert_eq!((a.len(), a.modified().ok()), (b.len(), b.modified().ok()));
        let copies = [
            shared_copy(&binary).expect("copy"),
            shared_copy(&other).expect("copy"),
        ];
        assert_ne!(copies[0], copies[1]);
        assert_eq!(
            copies
                .iter()
                .map(|copy| std::fs::read(copy).expect("copy"))
                .collect::<Vec<_>>(),
            [
                std::fs::read(&binary).expect("binary"),
                std::fs::read(&other).expect("other")
            ]
        );
        // A rebuild in place with the same size and time is another build, even
        // when it lands in the clock tick of the first build's change time.
        let mut rebuilt = b"\x7fELF".to_vec();
        rebuilt.extend([b'2'; 4096]);
        std::fs::write(&binary, &rebuilt).expect("rebuild");
        set_time(&binary);
        assert_eq!(
            std::fs::read(shared_copy(&binary).expect("copy")).expect("copy"),
            rebuilt
        );
    }

    #[test]
    fn a_concurrent_first_use_waits_for_the_first_copy() {
        let Some((root, binary)) = lane("a_concurrent_first_use_waits_for_the_first_copy") else {
            return;
        };
        let cache = root.join(SHARED).join(digest(&binary).expect("digest"));
        std::fs::create_dir_all(&cache).expect("cache");
        let names = |cache: &Path| {
            let mut names: Vec<String> = std::fs::read_dir(cache)
                .expect("cache")
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        let lock = std::fs::File::create(cache.join(".lock")).expect("lock");
        lock.lock().expect("lock");
        let source = binary.clone();
        let second = std::thread::spawn(move || shared_copy(&source));
        std::thread::sleep(std::time::Duration::from_secs(1));
        assert!(!second.is_finished());
        assert_eq!(names(&cache), [".lock"]);
        let first = cache.join("step-cli");
        std::fs::copy(&binary, &first).expect("first copy");
        drop(lock);
        assert_eq!(second.join().expect("thread").expect("copy"), first);
        assert_eq!(names(&cache), [".lock", "step-cli"]);
    }

    #[test]
    fn direct_use_without_a_lane_keeps_a_private_root_removed_at_exit() {
        let test = "direct_use_without_a_lane_keeps_a_private_root_removed_at_exit";
        if !is_child() {
            let directory = tempfile::tempdir().expect("tempdir");
            let env = [
                (ROOT_VARIABLE, OsStr::new("")),
                ("TMPDIR", directory.path().as_os_str()),
            ];
            step_cli_lane(module_path!(), test, &env);
            return;
        }
        use crate::libraries::journeys::client::StepCli;
        use std::os::unix::fs::PermissionsExt;
        let sessions: Vec<StepCli> = (0..2).map(|_| StepCli::new().expect("session")).collect();
        for (number, cli) in sessions.iter().enumerate() {
            std::fs::create_dir(cli.directory.join("config")).expect("config");
            std::fs::write(
                cli.directory.join("config").join("configuration.json"),
                number.to_string(),
            )
            .expect("configuration");
        }
        let root = run_root().expect("root");
        let mode =
            |path: &Path| std::fs::metadata(path).expect("mode").permissions().mode() & 0o7777;
        assert_eq!(mode(&root), 0o700);
        // mkdtemp's sessions, which hold step-cli's credentials, are private too.
        assert!(sessions.iter().all(|cli| mode(&cli.directory) == 0o700));
        let name = root
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned();
        assert!(name.starts_with("step-e2e-process-") && name != "step-e2e-process-");
        assert_eq!(
            std::env::temp_dir().canonicalize().ok(),
            root.parent().and_then(|parent| parent.canonicalize().ok())
        );
        let configs: Vec<String> = sessions
            .iter()
            .map(|cli| {
                std::fs::read_to_string(cli.directory.join("config").join("configuration.json"))
                    .expect("configuration")
            })
            .collect();
        assert_eq!(configs, ["0", "1"]);
        let parents: HashSet<&Path> = sessions
            .iter()
            .filter_map(|cli| cli.directory.parent())
            .collect();
        assert_eq!(parents, HashSet::from([root.as_path()]));
        let paths: HashSet<&Path> = sessions.iter().map(|cli| cli.binary.as_path()).collect();
        assert_eq!(paths.len(), 2);
        // What the runner does when the run ends, as scratch.py's atexit hook.
        remove_process_root();
        assert!(!root.exists());
    }

    #[test]
    fn only_a_change_older_than_a_tick_or_a_second_is_trusted() {
        use std::time::{Duration, UNIX_EPOCH};
        let at = |seconds: u64, nanoseconds: u32| UNIX_EPOCH + Duration::new(seconds, nanoseconds);
        assert!(settled((100, 0), at(101, 0)));
        assert!(!settled((100, 0), at(100, 999_999_999)));
        assert!(!settled((100, 500), at(100, 500)));
        assert!(!settled((200, 0), at(100, 0)));
        assert!(!settled((-1, 0), at(100, 0)));
    }

    #[test]
    fn only_a_dedicated_root_is_ever_removed() {
        let root = PathBuf::from("/tmp/lane/step-e2e-core");
        assert_eq!(dedicated(Some(root.clone().into_os_string())), Some(root));
        assert_eq!(dedicated(Some(std::env::temp_dir().into_os_string())), None);
        assert_eq!(dedicated(Some("".into())), None);
        assert_eq!(dedicated(None), None);
    }
}
