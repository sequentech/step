// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The step-robot binary's exit status: errors in the test data fail a
//! `--dryrun --require-ported` run, the workflow's gate, and a malformed
//! selection pattern is an error rather than a pattern that matches nothing.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::Path;
use std::process::{Command, Output};

fn step_robot(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_step-robot"))
        .current_dir(directory)
        .args(["--output", "NONE", "--console", "quiet"])
        .args(args)
        .output()
        .expect("running step-robot")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn data_errors_fail_a_require_ported_dry_run() {
    let directory = tempfile::tempdir().expect("temporary directory");
    std::fs::write(
        directory.path().join("broken.robot"),
        "*** Settings ***\nResource    missing.resource\nVariables    values.py\n\n\
         *** Unknown Section ***\nx\n\n*** Test Cases ***\nCase\n    No Operation\n",
    )
    .expect("suite");
    let gate = step_robot(
        directory.path(),
        &["--dryrun", "--require-ported", "broken.robot"],
    );
    let errors = stderr(&gate);
    assert_eq!(gate.status.code(), Some(252), "{errors}");
    for expected in [
        "unrecognised section header \"*** Unknown Section ***\"",
        "importing resource 'missing.resource' failed",
        "variable files ('values.py') are not supported",
        // The missing resource is reported as unreadable and as a failed import.
        "--require-ported: the test data has 4 errors",
    ] {
        assert!(errors.contains(expected), "{expected:?} in:\n{errors}");
    }
    // Without the gate, data errors are reported and the passing test decides.
    let plain = step_robot(directory.path(), &["--dryrun", "broken.robot"]);
    assert_eq!(plain.status.code(), Some(0), "{}", stderr(&plain));
    assert!(stderr(&plain).contains("unrecognised section header"));
}

#[test]
fn a_clean_require_ported_dry_run_passes() {
    let directory = tempfile::tempdir().expect("temporary directory");
    std::fs::write(
        directory.path().join("clean.robot"),
        "*** Test Cases ***\nCase\n    No Operation\n",
    )
    .expect("suite");
    let output = step_robot(
        directory.path(),
        &["--dryrun", "--require-ported", "clean.robot"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
}

#[test]
fn a_malformed_selection_pattern_is_an_error() {
    let directory = tempfile::tempdir().expect("temporary directory");
    std::fs::write(
        directory.path().join("tagged.robot"),
        "*** Test Cases ***\nCase\n    [Tags]    lane-core\n    No Operation\n",
    )
    .expect("suite");
    let output = step_robot(
        directory.path(),
        &["--dryrun", "--exclude", "lane-[z-a]", "tagged.robot"],
    );
    assert_eq!(output.status.code(), Some(252), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("--exclude: Invalid pattern 'lane-[z-a]'."),
        "{}",
        stderr(&output)
    );
}
