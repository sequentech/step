// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The failure record of a generated election, `random-election/<seed>.json`
//! in the results directory, and the commands that replay a seed.

use std::path::{Path, PathBuf};

use serde_json::{json, Value as Json};

use super::model::Election;
use super::reference::Count;
use super::shrink::Size;
use crate::tools::product::runner_command;

/// The record format's version.
pub const VERSION: u32 = 1;
/// The folder of the records in the results directory.
pub const FOLDER: &str = "random-election";
/// The core suite, from the battery directory.
pub const CORE_SUITE: &str = "tally/random_elections.robot";
/// The stack suite, from the battery directory.
pub const STACK_SUITE: &str = "tally/random_election_stack.robot";
/// The core case that counts the fixed seeds and the pinned elections.
pub const LISTED_CASE: &str =
    "Velvet counts the random elections of the fixed seeds and the pinned elections as the reference does";
/// The core case that counts the election of `RANDOM_SEED` alone.
pub const CORE_CASE: &str =
    "Velvet counts the random election of RANDOM_SEED as the reference does";
/// The stack case.
pub const STACK_CASE: &str =
    "The stack stores the results of the random election of RANDOM_SEED as the reference counts them";
/// The stack case that runs the pinned stack elections.
pub const PINNED_STACK_CASE: &str =
    "The stack stores the results of the pinned stack elections as the reference counts them";
/// The battery's suites, from the checkout.
const BATTERY: &str = "scripts/e2e/robot/battery";

/// A lane that runs generated elections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    /// Velvet without services.
    Core,
    /// A whole election on the stack.
    Stack,
}

impl Lane {
    /// The lane's name in the battery.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Stack => "stack",
        }
    }

    fn suite(self) -> &'static str {
        match self {
            Self::Core => CORE_SUITE,
            Self::Stack => STACK_SUITE,
        }
    }

    fn case(self) -> &'static str {
        match self {
            Self::Core => CORE_CASE,
            Self::Stack => STACK_CASE,
        }
    }
}

/// The battery run that replays `seed` on `product`'s checkout.
pub fn replay(lane: Lane, seed: u64, product: &str) -> String {
    format!(
        "{} --lanes {} --paths {} --seed {seed} --test \"{}\"",
        runner_command(product),
        lane.as_str(),
        lane.suite(),
        lane.case()
    )
}

/// The same case run straight with step-robot.
pub fn replay_robot(lane: Lane, seed: u64) -> String {
    format!(
        "step-robot --variable RANDOM_SEED:{seed} --test \"{}\" {BATTERY}/{}",
        lane.case(),
        lane.suite()
    )
}

/// The failure message's replay lines.
pub fn replay_lines(lane: Lane, seed: u64, product: &str) -> String {
    format!(
        "Replay: {}\n    or: {}",
        replay(lane, seed, product),
        replay_robot(lane, seed)
    )
}

/// The failure message's replay lines of a pinned election: the case that
/// counts every pinned election (the file is the election, whatever the
/// generator draws today).
pub fn replay_pinned(file: &str, product: &str) -> String {
    format!(
        "Replay (counts {file} with the fixed seeds): {} --lanes core --paths {CORE_SUITE} --test \"{LISTED_CASE}\"",
        runner_command(product)
    )
}

/// What a record holds.
pub struct Record<'a> {
    /// The lane.
    pub lane: Lane,
    /// The case that found the failure.
    pub test: &'a str,
    /// The product line.
    pub product: &'a str,
    /// The shrunk election.
    pub election: &'a Election,
    /// The reference count of the shrunk election.
    pub expected: &'a Count,
    /// The product's count of the shrunk election, when it counted.
    pub actual: Option<&'a Count>,
    /// What went wrong with the shrunk election.
    pub problems: &'a [String],
    /// The size of the election as drawn.
    pub shrunk_from: &'a Size,
}

/// The record as JSON.
pub fn to_json(record: &Record<'_>) -> Json {
    json!({
        "version": VERSION,
        "seed": record.election.seed,
        "lane": record.lane.as_str(),
        "test": record.test,
        "replay": replay(record.lane, record.election.seed, record.product),
        "election": record.election,
        "expected": record.expected,
        "actual": record.actual,
        "problems": record.problems,
        "shrunk_from": record.shrunk_from,
    })
}

/// Writes the record under `results` as `<name>.json`; returns its path.
///
/// # Errors
/// When it cannot be written.
pub fn write(results: &Path, name: &str, record: &Record<'_>) -> Result<PathBuf, String> {
    let folder = results.join(FOLDER);
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("creating {}: {error}", folder.display()))?;
    let path = folder.join(format!("{name}.json"));
    let text = serde_json::to_string_pretty(&to_json(record))
        .map_err(|error| format!("writing the record: {error}"))?;
    std::fs::write(&path, text + "\n")
        .map_err(|error| format!("writing {}: {error}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replays_name_the_lane_suite_case_and_seed() {
        let core = replay(Lane::Core, 42, "ovcs");
        assert_eq!(
            core,
            "scripts/e2e/run-battery.sh --lanes core --paths tally/random_elections.robot --seed 42 \
             --test \"Velvet counts the random election of RANDOM_SEED as the reference does\""
        );
        assert!(replay(Lane::Stack, 7, "release-10.1")
            .starts_with("scripts/e2e/run.sh --suite robot --lanes stack"));
        assert!(replay_robot(Lane::Core, 42).contains("--variable RANDOM_SEED:42"));
        assert!(replay_lines(Lane::Stack, 3, "ovcs").contains(STACK_SUITE));
    }

    #[test]
    fn the_suites_hold_the_replayed_cases() {
        let battery = crate::libraries::fixtures::repository_root().join(BATTERY);
        for lane in [Lane::Core, Lane::Stack] {
            let text = std::fs::read_to_string(battery.join(lane.suite())).expect("suite");
            assert!(text.contains(lane.case()), "{}", lane.suite());
            assert!(text.contains("${RANDOM_SEED}"));
        }
        let core = std::fs::read_to_string(battery.join(CORE_SUITE)).expect("suite");
        assert!(core.contains(LISTED_CASE));
        let stack = std::fs::read_to_string(battery.join(STACK_SUITE)).expect("suite");
        assert!(stack.contains(PINNED_STACK_CASE));
        assert!(replay_pinned("lot-tie.json", "ovcs").contains(LISTED_CASE));
    }
}
