// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot`: runs STEP's `.robot` test data with Rust keyword libraries.
//!
//! The options mirror the Robot Framework options STEP's scripts use.

#![deny(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use clap::Parser;
use robot_rust::cli;

use step_robot::exec::Runner;
use step_robot::output::{self, Message, SuiteResult};

/// Command-line options, named as Robot Framework names them.
#[derive(Parser, Debug)]
#[command(
    name = "step-robot",
    version,
    about = "Run STEP's Robot Framework test data with Rust keyword libraries"
)]
struct Cli {
    /// Suite files or directories.
    #[arg(required_unless_present_any = ["progress", "explorer_from"])]
    paths: Vec<PathBuf>,
    #[command(flatten)]
    options: cli::Options,
    /// A run listener. `LaneGuard` is built in.
    #[arg(long)]
    listener: Vec<String>,
    /// Write Election Test Explorer data to this directory: `explorer.jsonl`
    /// while the run goes on, then `explorer.json`.
    #[arg(long)]
    explorer: Option<PathBuf>,
    /// Convert this `output.xml` (from step-robot or Robot Framework) into
    /// `explorer.json` in the --explorer directory, then exit.
    #[arg(long = "explorer-from", requires = "explorer")]
    explorer_from: Option<PathBuf>,
}

struct LiveExplorer(step_robot::explorer::Live);

impl step_robot::exec::RunListener for LiveExplorer {
    fn end_test(
        &mut self,
        suite_long_name: &str,
        source: Option<&str>,
        result: &step_robot::output::TestResult,
    ) {
        self.0.test(suite_long_name, source, result);
    }
}

struct Battery {
    listener: Option<String>,
    explorer: Option<PathBuf>,
    metadata: Vec<(String, String)>,
}

impl cli::Hooks for Battery {
    fn before_run(
        &mut self,
        runner: &mut Runner,
        name: &str,
        metadata: &[(String, String)],
    ) -> Result<()> {
        if let Some(listener) = &self.listener {
            // Like Robot, report listeners that cannot start and continue the run.
            if let Err(error) = step_robot::libraries::lane_guard::install(runner) {
                eprintln!("[ ERROR ] Taking listener '{listener}' into use failed: {error}");
            }
        }
        if let Some(dir) = &self.explorer {
            self.metadata =
                step_robot::explorer::run_metadata(metadata, |key| std::env::var(key).ok());
            let live = step_robot::explorer::Live::start(dir, name, &self.metadata)?;
            runner.add_listener(Box::new(LiveExplorer(live)));
        }
        Ok(())
    }

    fn after_run(&mut self) {
        // Close before thread-local destructors run. The socket needs the RNG to send a close frame.
        step_robot::browser::session::stop();
        step_robot::libraries::election_stack::cleanup_imported();
        step_robot::libraries::event_contracts::cleanup_imported();
        step_robot::libraries::shared_events::cleanup_ready();
        step_robot::libraries::scratch::remove_process_root();
    }

    fn report(
        &self,
        result: &SuiteResult,
        errors: &[Message],
        generated: &DateTime<Local>,
    ) -> Result<()> {
        if let Some(dir) = &self.explorer {
            let xml = output::render(result, errors, generated);
            let interrupted =
                step_robot::exec::stop_requested().load(std::sync::atomic::Ordering::SeqCst);
            step_robot::explorer::write_run_of(&xml, dir, &self.metadata, interrupted)
                .with_context(|| format!("writing the Explorer data in {}", dir.display()))?;
        }
        Ok(())
    }
}

fn run(cli: Cli) -> Result<u8> {
    if !cli.options.progress {
        if let (Some(input), Some(dir)) = (&cli.explorer_from, &cli.explorer) {
            let xml = std::fs::read_to_string(input)
                .with_context(|| format!("reading {}", input.display()))?;
            step_robot::explorer::write_from_xml(&xml, dir)?;
            println!("Explorer: {}", dir.join("explorer.json").display());
            return Ok(0);
        }
        if let Some(listener) = cli
            .listener
            .iter()
            .find(|name| !name.ends_with("LaneGuard"))
        {
            eprintln!("[ ERROR ] Listener '{listener}' is not available in step-robot.");
            return Ok(252);
        }
    }
    let registry = step_robot::registry::standard(step_robot::libraries::all());
    let mut battery = Battery {
        listener: cli.listener.into_iter().next(),
        explorer: cli.explorer,
        metadata: Vec::new(),
    };
    cli::run(cli.options, &cli.paths, registry, &mut battery)
}

fn main() -> ExitCode {
    // `step-robot TOOL ARGS...` runs a harness tool (see `step_robot::tools`).
    if let Some(code) = step_robot::tools::dispatch(&std::env::args().collect::<Vec<_>>()) {
        return ExitCode::from(code);
    }
    cli::exit_code(run(Cli::parse()))
}
