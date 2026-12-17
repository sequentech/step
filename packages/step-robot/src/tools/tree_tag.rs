// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot tree-tag`: the portal images' tag for `STEP_E2E_IMAGE_TAG=tree`,
//! HEAD's short hash, or `HEAD-dirty-DIGEST` when the checkout has uncommitted
//! changes, so a run on a shared Docker host never replaces another checkout's
//! portal images. Ported from the Python run-battery.sh ran inline.
//!
//! The digest is the first 12 hex digits of SHA-256 over `git diff HEAD
//! --binary`, then each untracked file's name, a NUL and its bytes (untracked
//! as `git ls-files -o --exclude-standard` lists them, `.cache` left out). An
//! untracked symbolic link counts with its target file's bytes, or, when it
//! points nowhere, with the path it holds.

use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context as _, Result};
use sha2::{Digest as _, Sha256};

fn git(checkout: &Path, arguments: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .current_dir(checkout)
        .args(arguments)
        .output()
        .context("running git")?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

/// What an untracked file adds to the digest: its bytes, a symbolic link's
/// target's, or the path a link that points nowhere holds.
fn untracked_bytes(path: &Path) -> Result<Vec<u8>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let target = std::fs::read_link(path)
                .with_context(|| format!("reading {}: {error}", path.display()))?;
            Ok(target.as_os_str().as_bytes().to_vec())
        }
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

/// The tag of the checkout in `checkout`.
///
/// # Errors
/// Git failing, or an untracked file that cannot be read.
pub fn tag_of(checkout: &Path) -> Result<String> {
    let head = String::from_utf8_lossy(&git(checkout, &["rev-parse", "--short=12", "HEAD"])?)
        .trim()
        .to_string();
    let diff = git(checkout, &["diff", "HEAD", "--binary"])?;
    let listed = git(
        checkout,
        &[
            "ls-files",
            "-o",
            "--exclude-standard",
            "-z",
            "--",
            ".",
            ":!.cache",
        ],
    )?;
    let untracked: Vec<&[u8]> = listed
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .collect();
    if diff.is_empty() && untracked.is_empty() {
        return Ok(head);
    }
    let mut digest = Sha256::new();
    digest.update(&diff);
    for name in untracked {
        digest.update(name);
        digest.update([0]);
        digest.update(untracked_bytes(
            &checkout.join(std::ffi::OsStr::from_bytes(name)),
        )?);
    }
    let hex = format!("{:x}", digest.finalize());
    Ok(format!("{head}-dirty-{}", &hex[..12]))
}

/// `step-robot tree-tag`.
///
/// # Errors
/// Git failing, or an untracked file that cannot be read.
pub fn run(args: &[String]) -> Result<u8> {
    if !args.is_empty() {
        eprintln!("usage: step-robot tree-tag");
        return Ok(2);
    }
    println!("{}", tag_of(Path::new("."))?);
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_git(checkout: &Path, arguments: &[&str]) {
        let status = Command::new("git")
            .current_dir(checkout)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(arguments)
            .status()
            .expect("git");
        assert!(status.success(), "git {arguments:?}");
    }

    #[test]
    fn an_untracked_link_that_points_nowhere_counts_by_its_path() {
        let directory = tempfile::tempdir().expect("directory");
        let checkout = directory.path();
        run_git(checkout, &["init", "-q"]);
        std::fs::write(checkout.join("kept.txt"), "kept").expect("file");
        run_git(checkout, &["add", "kept.txt"]);
        run_git(checkout, &["commit", "-q", "-m", "first"]);
        let clean = tag_of(checkout).expect("clean tag");
        assert!(!clean.contains("dirty"), "{clean}");
        std::os::unix::fs::symlink("nowhere", checkout.join("dangling")).expect("link");
        let dangling = tag_of(checkout).expect("a dangling link is no error");
        assert!(
            dangling.starts_with(&format!("{clean}-dirty-")),
            "{dangling}"
        );
        std::fs::remove_file(checkout.join("dangling")).expect("unlink");
        std::os::unix::fs::symlink("elsewhere", checkout.join("dangling")).expect("link");
        assert_ne!(tag_of(checkout).expect("tag"), dangling);
    }
}
