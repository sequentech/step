// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot tree-tag`: the portal images' tag for `STEP_E2E_IMAGE_TAG=tree`,
//! HEAD's short hash, or `HEAD-dirty-DIGEST` when the checkout has uncommitted
//! changes, so a run on a shared Docker host never replaces another checkout's
//! portal images. Ported from the Python run-battery.sh ran inline.
//!
//! The digest is the first 12 hex digits of SHA-256 over `git diff HEAD
//! --binary`, then each untracked file's name, a NUL and its bytes (untracked
//! as `git ls-files -o --exclude-standard` lists them, `.cache` left out).

use std::os::unix::ffi::OsStrExt as _;
use std::process::Command;

use anyhow::{bail, Context as _, Result};
use sha2::{Digest as _, Sha256};

fn git(arguments: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("git")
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

/// The tag of the checkout in the current directory.
///
/// # Errors
/// Git failing, or an untracked file that cannot be read.
pub fn tag() -> Result<String> {
    let head = String::from_utf8_lossy(&git(&["rev-parse", "--short=12", "HEAD"])?)
        .trim()
        .to_string();
    let diff = git(&["diff", "HEAD", "--binary"])?;
    let listed = git(&[
        "ls-files",
        "-o",
        "--exclude-standard",
        "-z",
        "--",
        ".",
        ":!.cache",
    ])?;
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
        let path = std::path::Path::new(std::ffi::OsStr::from_bytes(name));
        digest.update(std::fs::read(path).with_context(|| format!("reading {}", path.display()))?);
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
    println!("{}", tag()?);
    Ok(0)
}
