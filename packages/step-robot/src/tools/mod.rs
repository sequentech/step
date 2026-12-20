// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The battery's harness tools, as `step-robot` subcommands: the shard
//! selection, the coverage gate, the harness and publication checks and the
//! small helpers `scripts/e2e/run-battery.sh` and the workflow call. They
//! were Python scripts under `scripts/e2e`; their options, outputs and exit
//! statuses are unchanged.
//!
//! `step-robot TOOL ARGS...` runs one; every other command line is a Robot
//! run. The tools read the checkout they run in: the nearest directory, from
//! the working directory up, that holds `scripts/e2e/robot/battery`.

use std::path::{Path, PathBuf};

pub mod background_seed;
pub mod benchmark_keys;
pub mod bootstrap;
pub mod check_harness;
pub mod coverage;
pub mod credential_issuer;
pub mod difflib;
pub mod image_plan;
pub mod plan_configurations;
pub mod product;
pub mod project_lock;
pub mod random_elections;
pub mod retry;
pub mod robot_data;
pub mod scan_artifacts;
pub mod select;
pub mod stories;
pub mod tree_tag;
pub mod withheld_summary;

/// One subcommand: its name and its entry point, given the arguments after the name.
type Tool = fn(&[String]) -> anyhow::Result<u8>;

/// Every tool, by subcommand name.
const TOOLS: &[(&str, Tool)] = &[
    ("background-seed", background_seed::run),
    ("benchmark-keys", benchmark_keys::run),
    ("bootstrap", bootstrap::run),
    ("check-harness", check_harness::run),
    ("coverage", coverage::run),
    ("credential-issuer", credential_issuer::run),
    ("image-plan", image_plan::run),
    ("plan-configurations", plan_configurations::run),
    ("product", product::run),
    ("project-lock", project_lock::run),
    ("random-elections", random_elections::run),
    ("retry", retry::run),
    ("scan-artifacts", scan_artifacts::run),
    ("select", select::run),
    ("tree-tag", tree_tag::run),
    ("withheld-summary", withheld_summary::run),
];

/// The names of the tools, for help text.
pub fn names() -> Vec<&'static str> {
    TOOLS.iter().map(|(name, _)| *name).collect()
}

/// Runs the tool `args[1]` names, if it names one, and returns its exit status.
pub fn dispatch(args: &[String]) -> Option<u8> {
    let name = args.get(1)?;
    let (_, tool) = TOOLS.iter().find(|(tool, _)| tool == name)?;
    Some(match tool(&args[2..]) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("step-robot {name}: {error:#}");
            1
        }
    })
}

/// The checkout: the nearest directory from the working directory up that
/// holds `scripts/e2e/robot/battery`, else the working directory.
pub fn root() -> PathBuf {
    let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    here.ancestors()
        .find(|dir| dir.join("scripts/e2e/robot/battery").is_dir())
        .map_or_else(|| here.clone(), Path::to_path_buf)
}

/// A path from `scripts/e2e/robot/` on, as the reports name suites; any other path as given.
pub fn relative(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    text.find("scripts/e2e/robot/")
        .map_or_else(|| text.clone(), |at| text[at..].to_string())
}

/// A path relative to the checkout when it lies inside it, else as given (Python's
/// `path.relative_to(ROOT) if path.is_relative_to(ROOT) else path`).
pub fn display_from(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_keeps_the_robot_tree() {
        assert_eq!(
            relative(Path::new("/w/step/scripts/e2e/robot/battery/a.robot")),
            "scripts/e2e/robot/battery/a.robot"
        );
        assert_eq!(
            relative(Path::new("/elsewhere/a.robot")),
            "/elsewhere/a.robot"
        );
    }
}
