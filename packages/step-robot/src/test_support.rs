// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Helpers for unit tests that need a lane's environment or a running keyword.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use crate::library::{KeywordDef, KwFn, LibraryDef, Scope};
use crate::output::Status;
use crate::registry::Registry;

const CHILD: &str = "STEP_ROBOT_TEST_CHILD";

/// Whether this process is a test's child (see [`in_child`]).
pub(crate) fn is_child() -> bool {
    std::env::var_os(CHILD).is_some()
}

/// Runs the calling test again in a child process with `env` added (an empty
/// value removes the variable), so the test reads its environment as a lane
/// does without changing this process's environment, which other tests read
/// at the same time. True in the child, which runs the test's body; the
/// parent returns false once the child passed.
#[allow(clippy::expect_used, clippy::panic)]
pub(crate) fn in_child(module: &str, test: &str, env: &[(&str, &OsStr)]) -> bool {
    if is_child() {
        return true;
    }
    let module = module.split_once("::").map_or(module, |(_, rest)| rest);
    let name = format!("{module}::{test}");
    let mut command = Command::new(std::env::current_exe().expect("the test binary"));
    command
        .args([name.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1");
    for (key, value) in env {
        if value.is_empty() {
            command.env_remove(key);
        } else {
            command.env(key, value);
        }
    }
    let output = command.output().expect("running the test binary");
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || !stdout.contains("test result: ok. 1 passed") {
        panic!(
            "{name} failed in its child process:\n{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    false
}

/// A lane for step-cli sessions under one temporary directory: `bin/step-cli`
/// (`STEP_E2E_BIN_DIR`), the run root `step-e2e-core` (`STEP_E2E_TMP_ROOT`)
/// and `out` (`STEP_E2E_OUTPUT_DIR`). In the parent it makes the directory and
/// runs the test in a child with the lane's environment and `env`, and returns
/// `None`; in the child it returns the directory.
#[allow(clippy::expect_used)]
pub(crate) fn step_cli_lane(module: &str, test: &str, env: &[(&str, &OsStr)]) -> Option<PathBuf> {
    if is_child() {
        let bin = PathBuf::from(std::env::var_os("STEP_E2E_BIN_DIR").expect("STEP_E2E_BIN_DIR"));
        return bin.parent().map(PathBuf::from);
    }
    let directory = tempfile::tempdir().expect("temporary directory");
    let bin = directory.path().join("bin");
    std::fs::create_dir(&bin).expect("bin");
    let mut binary = b"\x7fELF".to_vec();
    binary.extend([b'0'; 4096]);
    std::fs::write(bin.join("step-cli"), binary).expect("step-cli");
    let root = directory.path().join("step-e2e-core");
    let out = directory.path().join("out");
    let mut all = vec![
        ("STEP_E2E_BIN_DIR", bin.as_os_str()),
        ("STEP_E2E_TMP_ROOT", root.as_os_str()),
        ("STEP_E2E_OUTPUT_DIR", out.as_os_str()),
    ];
    all.extend_from_slice(env);
    in_child(module, test, &all);
    None
}

/// Runs `body` as the only keyword of a one-test suite and returns the test's
/// status and message: a keyword's view of the runner for library methods that log.
#[allow(clippy::expect_used)]
pub(crate) fn run_keyword(body: KwFn) -> (Status, String) {
    let directory = tempfile::tempdir().expect("temporary directory");
    let suite = directory.path().join("probe.robot");
    std::fs::write(
        &suite,
        "*** Settings ***\nLibrary    Probe\n\n*** Test Cases ***\nProbe\n    Probe Body\n",
    )
    .expect("suite");
    let probe = LibraryDef {
        name: "Probe".into(),
        scope: Scope::Global,
        create: crate::library::no_state,
        keywords: vec![KeywordDef::native("Probe Body", &[], body)],
    };
    let registry = Rc::new(Registry::standard(vec![probe]));
    let mut errors = crate::suite::BuildErrors::default();
    let mut root =
        crate::suite::build(std::slice::from_ref(&suite), None, &mut errors).expect("suite builds");
    let mut runner = crate::exec::Runner::new(
        registry,
        crate::exec::RunOptions {
            dry_run: false,
            variables: Vec::new(),
            metadata: Vec::new(),
            output_dir: directory.path().to_path_buf(),
            output_file: None,
            require_ported: false,
            verbose_console: false,
        },
    );
    let result = runner.run(&mut root);
    let test = result.tests.first().expect("the probe test");
    (test.status, test.message.clone())
}

// Synthetic credentials of FailureSummaryTests and its neighbours in scripts/e2e/test_robot.py.

/// A credential value no output may keep.
pub(crate) const SYNTHETIC_SECRET: &str = "Qz7Xw9Kp3Lm2Vb8NcR4t";
/// A token no output may keep any segment of.
pub(crate) const SYNTHETIC_JWT: &str =
    "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJyb2JvdC1wcm9iZSJ9.U2lnbmF0dXJlT2ZUaGVQcm9iZQ";

/// Every run of five characters of `secret` that survives in `text`.
pub(crate) fn fragments_left(text: &str, secret: &str) -> Vec<String> {
    const SIZE: usize = 5;
    let chars: Vec<char> = secret.chars().collect();
    (0..(chars.len() + 1).saturating_sub(SIZE))
        .map(|start| chars[start..start + SIZE].iter().collect::<String>())
        .filter(|fragment| text.contains(fragment.as_str()))
        .collect()
}
