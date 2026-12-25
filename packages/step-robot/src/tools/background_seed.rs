// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot background-seed`: the seed of the seeded background suites, as
//! the battery's run script (`run-battery.sh` on OVCS, `run.sh` on 10.1)
//! passes it to every lane.
//!
//! The seed comes from the run script's `--seed N`, else
//! `STEP_ROBOT_BACKGROUND_SEED`, else 1. It reaches Robot as `--variable
//! BACKGROUND_SEED:N`, the variable both the core ballot backgrounds and the
//! stack tally background read, and is recorded in the results directory with
//! the commands that replay it.
//!
//! ```text
//! step-robot background-seed [--seed N] [--record FILE]   # prints "N source"
//! ```

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use clap::Parser;
use serde_json::json;

use crate::libraries::py::{repr_str, Dumps};

/// The seed when neither the flag nor the environment gives one.
pub const DEFAULT: u64 = 1;
/// The environment variable that gives the seed.
pub const ENVIRONMENT: &str = "STEP_ROBOT_BACKGROUND_SEED";
/// The Robot variable the seeded suites read.
pub const ROBOT_VARIABLE: &str = "BACKGROUND_SEED";
/// The stack case that replays a seed.
pub const STACK_CASE: &str =
    "A seeded background of five area settings leaves the mayoral tally unchanged";

/// `(seed, source)`: an explicit seed wins over the environment, which wins over the default.
///
/// # Errors
/// A seed that is not a non-negative integer.
pub fn resolve(
    explicit: Option<&str>,
    environment: Option<&str>,
) -> Result<(u64, &'static str), String> {
    for (value, source) in [(explicit, "flag"), (environment, "environment")] {
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            continue;
        };
        let text = value.trim();
        if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(format!(
                "A background seed is a non-negative integer, not {}",
                repr_str(value)
            ));
        }
        let seed = text
            .parse()
            .map_err(|_| format!("A background seed is at most {}, not {text}", u64::MAX))?;
        return Ok((seed, source));
    }
    Ok((DEFAULT, "default"))
}

/// One-line commands that rerun both seeded background suites with this seed from a checkout
/// whose battery runs with `runner` (`super::product::runner_command`).
pub fn replay(seed: u64, runner: &str) -> serde_json::Value {
    json!({
        "core": format!("{runner} --lanes core --paths ballot --seed {seed} --include family:ballot-background"),
        "stack": format!("{runner} --lanes stack --paths tally --seed {seed} --test \"{STACK_CASE}\""),
    })
}

/// The record run-battery.sh leaves in the results directory, as `json.dumps(indent=2)` writes it.
pub fn record(seed: u64, source: &str, runner: &str) -> String {
    let indented = Dumps {
        item: ",",
        key: ": ",
        sort_keys: false,
        indent: Some(2),
    };
    indented.write(&json!({"seed": seed, "source": source, "replay": replay(seed, runner)})) + "\n"
}

#[derive(Parser)]
#[command(
    name = "step-robot background-seed",
    about = "The seed of the seeded background suites, as run-battery.sh passes it to every lane."
)]
struct Args {
    #[arg(long, allow_hyphen_values = true)]
    seed: Option<String>,
    #[arg(long)]
    record: Option<PathBuf>,
}

/// `step-robot background-seed ARGS...`.
///
/// # Errors
/// A record that cannot be written.
pub fn run(args: &[String]) -> Result<u8> {
    let args = match Args::try_parse_from(
        std::iter::once("step-robot background-seed".to_string()).chain(args.iter().cloned()),
    ) {
        Ok(args) => args,
        Err(error) => {
            let _ = error.print();
            return Ok(if error.use_stderr() { 2 } else { 0 });
        }
    };
    let environment = std::env::var(ENVIRONMENT).ok();
    let (seed, source) = match resolve(args.seed.as_deref(), environment.as_deref()) {
        Ok(resolved) => resolved,
        Err(message) => {
            eprintln!("{message}");
            return Ok(2);
        }
    };
    if let Some(path) = &args.record {
        let named = crate::libraries::product::product_of(&super::root())
            .map_err(|error| anyhow::anyhow!(error.message))?;
        std::fs::write(
            path,
            record(seed, source, super::product::runner_command(&named)),
        )
        .with_context(|| format!("writing {}", path.display()))?;
    }
    println!("{seed} {source}");
    Ok(0)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
