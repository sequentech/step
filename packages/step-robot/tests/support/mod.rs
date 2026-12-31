// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! What the run-script tests share: the checkout, executable fakes written as
//! POSIX shell scripts, and the rule for a host tool a test needs.
//!
//! A test that needs a tool the host lacks (bash, flock, ...) skips locally;
//! under `STEP_E2E_REQUIRE_TOOLS=1`, which the robot-election workflow sets
//! where it installs every tool, it fails instead, so a skip never hides that
//! a test did not run.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::{Path, PathBuf};

/// The variable that turns a missing tool from a skip into a failure.
pub const REQUIRE_TOOLS: &str = "STEP_E2E_REQUIRE_TOOLS";

/// The checkout this test crate belongs to.
#[allow(
    dead_code,
    reason = "shared by the test crates, and not every one uses it"
)]
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout")
}

/// The step-robot this crate built.
#[allow(
    dead_code,
    reason = "shared by the test crates, and not every one uses it"
)]
pub fn step_robot() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_step-robot"))
}

/// Whether a missing tool fails the test (`STEP_E2E_REQUIRE_TOOLS=1`) instead of skipping it.
pub fn tools_required(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Skips the calling test for want of `what` (it returns true and the test returns), or
/// fails it when `STEP_E2E_REQUIRE_TOOLS=1`.
pub fn lacking(what: &str) -> bool {
    lacking_under(std::env::var(REQUIRE_TOOLS).ok().as_deref(), what)
}

/// [`lacking`] with the variable's value given.
pub fn lacking_under(required: Option<&str>, what: &str) -> bool {
    assert!(
        !tools_required(required),
        "needs {what}, which STEP_E2E_REQUIRE_TOOLS=1 requires"
    );
    eprintln!("skipped: needs {what}");
    true
}

/// `name` on the `PATH`, if any.
pub fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|directory| directory.join(name))
        .find(|candidate| {
            use std::os::unix::fs::PermissionsExt;
            candidate.metadata().is_ok_and(|metadata| {
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            })
        })
}

/// True (and the test skips, or fails under `STEP_E2E_REQUIRE_TOOLS=1`) when one of `tools`
/// is not on the `PATH`.
pub fn missing_any(tools: &[&str]) -> bool {
    tools
        .iter()
        .find(|tool| on_path(tool).is_none())
        .is_some_and(|tool| lacking(tool))
}

/// Writes `text` to `path` as an executable, its directory made if needed.
#[allow(
    dead_code,
    reason = "shared by the test crates, and not every one uses it"
)]
pub fn executable(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Copies the checkout's `relative` to the same place under `to`, keeping it executable.
#[allow(
    dead_code,
    reason = "shared by the test crates, and not every one uses it"
)]
pub fn copy_from_checkout(relative: &str, to: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let target = to.join(relative);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::copy(root().join(relative), &target)
        .unwrap_or_else(|error| panic!("{relative}: {error}"));
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The lock file `step-robot project-lock` (and `scripts/e2e/flock-claim.sh`) takes for
/// `project`, its private directory made if needed.
#[allow(
    dead_code,
    reason = "shared by the test crates, and not every one uses it"
)]
pub fn project_lock_path(project: &str) -> PathBuf {
    use std::os::unix::fs::DirBuilderExt;
    let directory = PathBuf::from(format!(
        "/tmp/step-e2e-project-locks-{}",
        rustix::process::getuid().as_raw()
    ));
    match std::fs::DirBuilder::new().mode(0o700).create(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => panic!("{}: {error}", directory.display()),
    }
    directory.join(project)
}

/// Holds `project`'s lock, as another run would, until the returned file is dropped.
#[allow(
    dead_code,
    reason = "shared by the test crates, and not every one uses it"
)]
pub fn hold_project_lock(project: &str) -> std::fs::File {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(project_lock_path(project))
        .unwrap();
    rustix::fs::flock(&file, rustix::fs::FlockOperation::LockExclusive).unwrap();
    file
}

/// A `PATH` of `first`, then the host's tools but `missing`: each host directory's
/// executables are linked into `directory`, all but `missing`.
#[allow(
    dead_code,
    reason = "shared by the test crates, and not every one uses it"
)]
pub fn path_without(missing: &str, first: &Path, directory: &Path) -> std::ffi::OsString {
    std::fs::create_dir_all(directory).unwrap();
    let host = std::env::var_os("PATH").unwrap_or_default();
    for entry in std::env::split_paths(&host)
        .filter_map(|host| std::fs::read_dir(host).ok())
        .flatten()
        .flatten()
    {
        let name = entry.file_name();
        let link = directory.join(&name);
        if name != missing && !link.exists() {
            let _ = std::os::unix::fs::symlink(entry.path(), link);
        }
    }
    std::env::join_paths([first, directory]).unwrap()
}
