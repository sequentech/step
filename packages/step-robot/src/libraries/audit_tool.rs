// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Runs the ballot stream's `battery_audit_ballot` tool, ported from
//! `scripts/e2e/robot/battery/portal/audit_tool.py`. Refusals by the product
//! are results too.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value as Json;

use super::fixtures;
use super::process::{self, NotFinished};
use super::py::{self, assertion};
use crate::exec::Ctx;
use crate::library::Failure;

/// The tool's name.
pub const NAME: &str = "battery_audit_ballot";
const TIMEOUT: Duration = Duration::from_secs(300);

/// The tool's path.
///
/// # Errors
/// When it is not built.
pub fn binary() -> Result<PathBuf, Failure> {
    [
        process::env_path("STEP_BALLOT_AUDIT_BIN"),
        process::in_bin_dir(NAME),
        Some(fixtures::repository_root().join(".cache/battery-target/debug/examples").join(NAME)),
    ]
    .into_iter()
    .flatten()
    .find(|path| path.is_file())
    .ok_or_else(|| assertion(format!("The {NAME} tool is missing; set STEP_BALLOT_AUDIT_BIN or install it in STEP_E2E_BIN_DIR")))
}

/// Runs one command and returns its `result`.
///
/// # Errors
/// When the tool cannot run or reports a failure.
pub fn run(
    ctx: &mut Ctx<'_>,
    command: &str,
    request: &Json,
    directory: &Path,
) -> Result<Json, Failure> {
    let request_path = directory.join(format!("{command}-request.json"));
    let answer_path = directory.join(format!("{command}-answer.json"));
    std::fs::write(&request_path, py::dumps(request))
        .map_err(|e| assertion(format!("writing {}: {e}", request_path.display())))?;
    let _ = std::fs::remove_file(&answer_path);
    let program = binary()?;
    let args = vec![
        command.to_string(),
        "--in".to_string(),
        request_path.to_string_lossy().into_owned(),
        "--out".to_string(),
        answer_path.to_string_lossy().into_owned(),
    ];
    let finished = match process::run(ctx, &program, &args, TIMEOUT, None, &[]) {
        Ok(finished) => finished,
        Err(NotFinished::TimedOut(_)) => {
            ctx.check_timeout()?;
            return Err(Failure::fail(format!(
                "TimeoutExpired: {}",
                process::timeout_expired(
                    &process::command_line(&program, &args),
                    TIMEOUT.as_secs()
                )
            )));
        }
        Err(NotFinished::Spawn(error)) => {
            return Err(assertion(format!(
                "{NAME} {command} could not start: {error}"
            )))
        }
    };
    if finished.code == 2 || !answer_path.is_file() {
        return Err(assertion(format!(
            "{NAME} {command} could not run (exit {}): {}",
            finished.code,
            py::tail(&finished.stderr, 500)
        )));
    }
    let text = std::fs::read_to_string(&answer_path)
        .map_err(|e| assertion(format!("reading {}: {e}", answer_path.display())))?;
    let answer: Json = py::json_loads(&text)?;
    let ok = answer
        .get("ok")
        .is_some_and(|ok| !super::settings::is_falsy(ok));
    if finished.code != 0 || !ok {
        let error = answer
            .get("error")
            .map_or_else(|| "None".to_string(), py::str);
        return Err(assertion(format!(
            "{NAME} {command} failed: {}",
            py::head(&error, 500)
        )));
    }
    answer
        .get("result")
        .cloned()
        .ok_or_else(|| py::key_error("result"))
}
