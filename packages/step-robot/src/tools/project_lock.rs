// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot project-lock`: holds a Compose project's claim across the run
//! script's re-execution and every process it starts. It takes the lock that
//! `scripts/e2e/flock-claim.sh` takes with `flock(1)` where no step-robot is at
//! hand, as does every other launcher of the checkout that claims a project:
//! the same file under `/tmp/step-e2e-project-locks-<uid>/`, the same `flock`,
//! the same inherited descriptor, so they all exclude each other.
//!
//! - `step-robot project-lock --check NAME`: exit 0 when this process inherited
//!   the claim of `NAME` (`STEP_E2E_PROJECT_LOCK_FD` names a descriptor of its
//!   lock file that holds the lock), else 1.
//! - `step-robot project-lock NAME [--] COMMAND [ARGS...]`: claims `NAME`, or
//!   keeps the inherited claim, and replaces itself with `COMMAND`, which
//!   inherits the descriptor and `STEP_E2E_PROJECT_LOCK_FD`. A claim another run
//!   holds exits 1 without waiting.
//!
//! Wrong arguments exit 2; a name that is not a Compose project, a lock
//! directory that is not private, or a command that cannot start exit 1.
//!
//! Every process the command starts inherits the descriptor, background ones
//! included (the battery's memory sampler and lane watchdog): the claim ends
//! when the last of them closes it. That is deliberate. A process that
//! outlives a killed run script may still act on the project (the watchdog
//! interrupts a lane's container), so the project must not be handed to a new
//! run until it ends; such a process must therefore end on its own.

use std::fs::File;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, IntoRawFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use anyhow::{bail, Context, Result};
use regex::Regex;
use rustix::fs::{flock, fstat, stat, FlockOperation, OFlags};
use rustix::io::{fcntl_setfd, Errno, FdFlags};

/// The variable that hands the claim's descriptor to the processes the command starts.
pub const DESCRIPTOR: &str = "STEP_E2E_PROJECT_LOCK_FD";

/// A Compose project name, as the run scripts accept it.
static PROJECT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]*$").expect("valid pattern"));

/// The directory of this user's project locks: deliberately independent of the
/// checkout, the output directory and `TMPDIR`, so two checkouts share it.
pub fn directory() -> PathBuf {
    PathBuf::from(format!(
        "/tmp/step-e2e-project-locks-{}",
        rustix::process::getuid().as_raw()
    ))
}

/// The lock file of `project`, its private directory made if needed.
///
/// # Errors
/// An invalid project name, or a directory another user owns or others can read.
pub fn lock_path(project: &str) -> Result<PathBuf> {
    if !PROJECT.is_match(project) {
        bail!("Invalid Compose project");
    }
    let directory = directory();
    match std::fs::DirBuilder::new().mode(0o700).create(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error).with_context(|| directory.display().to_string()),
    }
    let metadata =
        std::fs::metadata(&directory).with_context(|| directory.display().to_string())?;
    if metadata.uid() != rustix::process::getuid().as_raw() || metadata.mode() & 0o077 != 0 {
        bail!(
            "Project lock directory must be private: {}",
            directory.display()
        );
    }
    Ok(directory.join(project))
}

/// The descriptor `STEP_E2E_PROJECT_LOCK_FD` names, borrowed for the rest of the process.
///
/// The number comes from the process that started this one, so no safe constructor can vouch
/// for it; this is the crate's only `unsafe`.
#[allow(
    unsafe_code,
    reason = "an inherited descriptor number has no safe BorrowedFd constructor"
)]
fn inherited_descriptor() -> Option<BorrowedFd<'static>> {
    let descriptor: RawFd = std::env::var(DESCRIPTOR).ok()?.trim().parse().ok()?;
    if descriptor < 0 {
        return None;
    }
    // SAFETY: `borrow_raw` needs a descriptor that is not -1 (checked above) and that stays
    // open while borrowed. This process never closes an inherited descriptor (the claim must
    // outlive the exec that follows), so an open one stays open for good, hence 'static. One
    // the parent did not leave open only makes `fstat` fail with EBADF, which reads as no
    // claim; no memory is involved, only the number handed to the kernel.
    Some(unsafe { BorrowedFd::borrow_raw(descriptor) })
}

/// The inherited descriptor, when it is `path`'s and holds (or now takes) its lock.
fn inherited(path: &Path) -> Option<BorrowedFd<'static>> {
    let descriptor = inherited_descriptor()?;
    let actual = fstat(descriptor).ok()?;
    let expected = stat(path).ok()?;
    if (actual.st_dev, actual.st_ino) != (expected.st_dev, expected.st_ino) {
        return None;
    }
    flock(descriptor, FlockOperation::NonBlockingLockExclusive).ok()?;
    Some(descriptor)
}

/// Opens and locks `path` without waiting; `None` when another run holds it.
fn claim(path: &Path) -> Result<Option<File>> {
    let no_follow = i32::try_from(OFlags::NOFOLLOW.bits()).context("O_NOFOLLOW")?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(no_follow)
        .open(path)
        .with_context(|| path.display().to_string())?;
    match flock(file.as_fd(), FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(Some(file)),
        Err(error) if error == Errno::WOULDBLOCK || error == Errno::AGAIN => Ok(None),
        Err(error) => Err(error).with_context(|| path.display().to_string()),
    }
}

/// What the arguments ask for.
#[derive(Debug, PartialEq, Eq)]
enum Request<'a> {
    Check(&'a str),
    Run(&'a str, &'a str, &'a [String]),
}

fn request(args: &[String]) -> Option<Request<'_>> {
    match args {
        [check, project] if check == "--check" => Some(Request::Check(project)),
        [check, ..] if check == "--check" => None,
        [project, separator, command, rest @ ..] if separator == "--" => {
            Some(Request::Run(project, command, rest))
        }
        [project, command, rest @ ..] if command != "--" => {
            Some(Request::Run(project, command, rest))
        }
        _ => None,
    }
}

fn claim_and_exec(project: &str, command: &str, rest: &[String]) -> Result<u8> {
    let path = lock_path(project)?;
    let keep = |descriptor: BorrowedFd<'_>| {
        fcntl_setfd(descriptor, FdFlags::empty()).context("keeping the lock across exec")
    };
    let descriptor = match inherited(&path) {
        Some(descriptor) => {
            keep(descriptor)?;
            descriptor.as_raw_fd()
        }
        None => {
            let Some(file) = claim(&path)? else {
                eprintln!("Project {project} is already claimed by another run");
                return Ok(1);
            };
            keep(file.as_fd())?;
            // Never unlink the file: competing processes must keep locking the same inode.
            file.into_raw_fd()
        }
    };
    let error = Command::new(command)
        .args(rest)
        .env(DESCRIPTOR, descriptor.to_string())
        .exec();
    bail!("{command}: {error}")
}

/// `step-robot project-lock ...`; see the module documentation.
///
/// # Errors
/// Never: every failure prints its reason and returns its exit status.
pub fn run(args: &[String]) -> Result<u8> {
    let Some(request) = request(args) else {
        eprintln!(
            "usage: step-robot project-lock --check NAME | step-robot project-lock NAME [--] COMMAND [ARGS...]"
        );
        return Ok(2);
    };
    let outcome = match request {
        Request::Check(project) => {
            lock_path(project).map(|path| u8::from(inherited(&path).is_none()))
        }
        Request::Run(project, command, rest) => claim_and_exec(project, command, rest),
    };
    Ok(outcome.unwrap_or_else(|error| {
        eprintln!("Could not claim E2E project: {error:#}");
        1
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_string()).collect()
    }

    #[test]
    fn the_arguments_name_a_check_or_a_command_and_nothing_else() {
        let check = strings(&["--check", "p"]);
        assert_eq!(request(&check), Some(Request::Check("p")));
        let plain = strings(&["p", "run.sh", "--keep"]);
        assert_eq!(
            request(&plain),
            Some(Request::Run("p", "run.sh", &plain[2..]))
        );
        let separated = strings(&["p", "--", "run.sh"]);
        assert_eq!(
            request(&separated),
            Some(Request::Run("p", "run.sh", &separated[3..]))
        );
        for wrong in [
            &[][..],
            &["--check"],
            &["--check", "p", "x"],
            &["p"],
            &["p", "--"],
        ] {
            assert_eq!(request(&strings(wrong)), None, "{wrong:?}");
        }
    }

    #[test]
    fn only_compose_project_names_get_a_lock() {
        for bad in ["", "Upper", "-dash", "a/b", "../escape", "a b"] {
            let error = lock_path(bad).unwrap_err().to_string();
            assert_eq!(error, "Invalid Compose project", "{bad}");
        }
        let path = lock_path("step-robot-lock-unit").unwrap();
        assert_eq!(path, directory().join("step-robot-lock-unit"));
    }
}
