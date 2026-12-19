// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot project-lock`, the claim a run script holds on its Compose
//! project: the Rust port of `scripts/e2e/project_lock.py`, taking the same
//! lock file, so the battery and the launchers still on the Python lock
//! exclude each other.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod support;

use std::process::{Command, Output};

/// A project name of this test alone: the lock directory is shared by every checkout.
fn project(name: &str) -> String {
    format!("step-robot-lock-{name}-{}", std::process::id())
}

fn project_lock(args: &[&str]) -> Output {
    Command::new(support::step_robot())
        .arg("project-lock")
        .args(args)
        .env_remove("STEP_E2E_PROJECT_LOCK_FD")
        .output()
        .expect("running step-robot")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn a_run_without_the_claim_is_told_so() {
    let output = project_lock(&["--check", &project("unclaimed")]);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
}

#[test]
fn the_command_inherits_the_claim_and_a_competing_run_is_refused() {
    if support::missing_any(&["sh"]) {
        return;
    }
    let name = project("held");
    let robot = support::step_robot();
    let robot = robot.display();
    // Inside the claim: the check passes, a second claimant (without the descriptor) is
    // refused, and a nested claim keeps the inherited descriptor.
    let script = format!(
        "set -e; '{robot}' project-lock --check {name}; echo checked; \
         if env -u STEP_E2E_PROJECT_LOCK_FD '{robot}' project-lock {name} true; then exit 9; fi; \
         echo refused; outer=$STEP_E2E_PROJECT_LOCK_FD; \
         '{robot}' project-lock {name} sh -c \"test \\$STEP_E2E_PROJECT_LOCK_FD = $outer\"; echo nested"
    );
    let output = project_lock(&[&name, "--", "sh", "-c", &script]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "checked\nrefused\nnested\n");
    assert!(
        text(&output.stderr).contains(&format!("Project {name} is already claimed by another run"))
    );
    // The lock file stays, so later claimants lock the same inode; the claim ended with the run.
    assert!(support::project_lock_path(&name).is_file());
    let again = project_lock(&[&name, "true"]);
    assert_eq!(again.status.code(), Some(0), "{}", text(&again.stderr));
}

#[test]
fn a_project_another_run_holds_is_refused_without_running_the_command() {
    let name = project("other");
    let marker = tempfile::tempdir().unwrap();
    let ran = marker.path().join("ran");
    let _holder = support::hold_project_lock(&name);
    let output = project_lock(&[&name, "touch", ran.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("already claimed by another run"));
    assert!(!ran.exists());
}

#[test]
fn a_descriptor_of_another_file_is_no_claim() {
    let name = project("elsewhere");
    let other = tempfile::NamedTempFile::new().unwrap();
    let output = Command::new("sh")
        .args([
            "-c",
            "exec 7<\"$1\"; exec \"$2\" project-lock --check \"$3\"",
            "sh",
        ])
        .arg(other.path())
        .arg(support::step_robot())
        .arg(&name)
        .env("STEP_E2E_PROJECT_LOCK_FD", "7")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
}

#[test]
fn bad_names_and_arguments_are_refused() {
    for name in ["Upper", "-dash", "../escape", "a/b"] {
        let output = project_lock(&[name, "true"]);
        assert_eq!(output.status.code(), Some(1), "{name}");
        assert!(
            text(&output.stderr).contains("Could not claim E2E project: Invalid Compose project"),
            "{name}: {}",
            text(&output.stderr)
        );
    }
    for args in [&[][..], &["--check"], &["only-a-name"], &["name", "--"]] {
        assert_eq!(project_lock(args).status.code(), Some(2), "{args:?}");
    }
    let missing = project_lock(&[&project("missing"), "/nonexistent/command"]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(text(&missing.stderr).contains("Could not claim E2E project: /nonexistent/command"));
}
