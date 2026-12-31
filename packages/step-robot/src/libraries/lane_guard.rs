// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The lane guard, ported from `scripts/e2e/journeys/lane_guard.py`.
//!
//! Before each suite with tests it checks the free space under the run root.
//! Below `STEP_E2E_SUITE_MIN_FREE_MB` the suite starts with a fatal error
//! naming the free space, so a leak stops the lane once instead of failing
//! every later case. At the end it reports the root's size and removes a
//! dedicated root.

use std::io::Write as _;
use std::path::PathBuf;

use anyhow::Result;

use super::scratch;
use crate::exec::{RunListener, Runner};

const MIB: u64 = 1024 * 1024;

struct LaneGuard {
    minimum: u64,
    root: PathBuf,
    report_each_suite: bool,
}

impl LaneGuard {
    fn low_space(&self) -> Option<String> {
        let free = match scratch::free_space(&self.root) {
            Ok(free) => free,
            Err(error) => {
                // shutil.disk_usage raises; Robot reports a failing listener method
                // as an error and carries on with the suite.
                let _ = writeln!(
                    std::io::stderr(),
                    "[ ERROR ] Calling method 'start_suite' of listener 'LaneGuard' failed: OSError: {error:#}"
                );
                return None;
            }
        };
        if free >= self.minimum {
            return None;
        }
        Some(format!(
            "Only {} MiB free under the run root {} (minimum {} MiB); the temporary root holds {} MiB. \
             Stopping the lane here.",
            free / MIB,
            self.root.display(),
            self.minimum / MIB,
            scratch::usage(&self.root) / MIB
        ))
    }
}

impl RunListener for LaneGuard {
    fn start_suite(&mut self, _long_name: &str) -> Option<String> {
        self.low_space()
    }

    fn end_suite(&mut self, long_name: &str) {
        if self.report_each_suite {
            let _ = writeln!(
                std::io::stdout(),
                "Temporary root after {long_name}: {} MiB",
                scratch::usage(&self.root) / MIB
            );
        }
    }

    fn close(&mut self) {
        let _ = writeln!(
            std::io::stdout(),
            "Temporary root at lane end: {} MiB",
            scratch::usage(&self.root) / MIB
        );
        scratch::remove(scratch::dedicated_root().as_deref());
    }
}

/// `int(os.environ.get(MINIMUM_VARIABLE) or 0) * MIB`, failing as Python's `int()` does.
///
/// # Errors
/// When the variable is set and not an integer.
fn minimum(value: Option<&str>) -> Result<u64> {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return Ok(0);
    };
    let megabytes = super::python_random::int_text(value)
        .and_then(|text| text.parse::<i128>().ok())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Creating listener 'LaneGuard' failed: ValueError: invalid literal for int() with base 10: {}",
                super::py::repr_str(value)
            )
        })?;
    // A negative minimum is never reached, as in Python.
    Ok(u64::try_from(megabytes.max(0))
        .unwrap_or(u64::MAX)
        .saturating_mul(MIB))
}

/// Adds the lane guard to a run.
///
/// # Errors
/// When `STEP_E2E_SUITE_MIN_FREE_MB` is not an integer, or the run root cannot be created.
pub fn install(runner: &mut Runner) -> Result<()> {
    let minimum = minimum(std::env::var("STEP_E2E_SUITE_MIN_FREE_MB").ok().as_deref())?;
    let root = scratch::run_root()?;
    runner.add_listener(Box::new(LaneGuard {
        minimum,
        root,
        report_each_suite: std::env::var("STEP_E2E_TMP_REPORT").is_ok_and(|value| value == "suite"),
    }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimum_reads_like_python_int() {
        assert_eq!(minimum(None).unwrap(), 0);
        assert_eq!(minimum(Some("")).unwrap(), 0);
        assert_eq!(minimum(Some(" 007 ")).unwrap(), 7 * MIB);
        assert_eq!(minimum(Some("-5")).unwrap(), 0);
        assert_eq!(
            minimum(Some("lots")).unwrap_err().to_string(),
            "Creating listener 'LaneGuard' failed: ValueError: invalid literal for int() with base 10: 'lots'"
        );
    }
}
