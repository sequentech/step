// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot`: runs STEP's `.robot` test data with Rust keyword libraries.
//!
//! The options mirror the Robot Framework options STEP's scripts use.

#![deny(unsafe_code)]

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use anyhow::{Context, Result};
use chrono::Local;
use clap::Parser;

use step_robot::exec::{RunOptions, Runner};
use step_robot::output::{self, Message};
use step_robot::registry::Registry;
use step_robot::suite::{self, BuildErrors, Selection};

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
    /// Check the data and keyword arguments without running library keywords.
    #[arg(long = "dryrun")]
    dry_run: bool,
    /// The output.xml file, relative to --outputdir; NONE writes none.
    #[arg(short = 'o', long, default_value = "output.xml")]
    output: String,
    /// The directory for outputs.
    #[arg(short = 'd', long = "outputdir", default_value = ".")]
    output_dir: PathBuf,
    /// Accepted for compatibility: step-robot writes no log.html.
    #[arg(short = 'l', long)]
    log: Option<String>,
    /// Accepted for compatibility: step-robot writes no report.html.
    #[arg(short = 'r', long)]
    report: Option<String>,
    /// The top suite's name.
    #[arg(short = 'N', long)]
    name: Option<String>,
    /// Run only tests whose tags match this pattern (AND, OR, NOT, * and ?).
    #[arg(short = 'i', long)]
    include: Vec<String>,
    /// Do not run tests whose tags match this pattern.
    #[arg(short = 'e', long)]
    exclude: Vec<String>,
    /// Run only tests whose name or long name matches this pattern.
    #[arg(short = 't', long)]
    test: Vec<String>,
    /// Run only suites whose name or long name matches this pattern.
    #[arg(short = 's', long)]
    suite: Vec<String>,
    /// Set a global variable: NAME:value.
    #[arg(short = 'v', long)]
    variable: Vec<String>,
    /// Set top suite metadata: NAME:value.
    #[arg(short = 'M', long)]
    metadata: Vec<String>,
    /// Do not fail when the selection leaves no tests.
    #[arg(long = "runemptysuite")]
    run_empty_suite: bool,
    /// Always exit with status 0 after a run.
    #[arg(long = "nostatusrc")]
    no_status_rc: bool,
    /// Accepted and ignored, for compatibility with Robot Framework's command
    /// lines: the keyword libraries are compiled in.
    #[arg(short = 'P', long = "pythonpath", value_name = "PATH")]
    _python_path: Vec<String>,
    /// A run listener. `LaneGuard` is built in.
    #[arg(long)]
    listener: Vec<String>,
    /// Console output: verbose, dotted, quiet or none.
    #[arg(long, default_value = "verbose")]
    console: String,
    /// In a dry run, fail tests that use keywords not yet ported to Rust, and
    /// fail the run (exit status 252) on any error in the test data.
    #[arg(long = "require-ported")]
    require_ported: bool,
    /// Print the ported and pending keyword counts per library, then exit.
    #[arg(long)]
    progress: bool,
    /// Write Election Test Explorer data to this directory: `explorer.jsonl`
    /// while the run goes on, then `explorer.json`.
    #[arg(long)]
    explorer: Option<PathBuf>,
    /// Convert this `output.xml` (from step-robot or Robot Framework) into
    /// `explorer.json` in the --explorer directory, then exit.
    #[arg(long = "explorer-from", requires = "explorer")]
    explorer_from: Option<PathBuf>,
    /// After a run, list the pending keywords the selected tests reached.
    #[arg(long = "list-pending")]
    list_pending: bool,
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

fn pair(text: &str) -> (String, String) {
    match text.split_once(':') {
        Some((name, value)) => (name.to_string(), value.to_string()),
        None => (text.to_string(), String::new()),
    }
}

fn run(cli: Cli) -> Result<u8> {
    let mut stdout = std::io::stdout();
    let registry = Rc::new(Registry::standard(step_robot::libraries::all()));
    if cli.progress {
        let mut total = (0, 0);
        for (library, (ported, pending)) in registry.progress() {
            writeln!(
                stdout,
                "{library:<24} {ported:>4} ported {pending:>4} pending"
            )?;
            total.0 += ported;
            total.1 += pending;
        }
        writeln!(
            stdout,
            "{:<24} {:>4} ported {:>4} pending",
            "Total", total.0, total.1
        )?;
        return Ok(0);
    }
    if let (Some(input), Some(dir)) = (&cli.explorer_from, &cli.explorer) {
        let xml = std::fs::read_to_string(input)
            .with_context(|| format!("reading {}", input.display()))?;
        step_robot::explorer::write_from_xml(&xml, dir)?;
        writeln!(stdout, "Explorer: {}", dir.join("explorer.json").display())?;
        return Ok(0);
    }
    let mut build_errors = BuildErrors::default();
    let mut root = match suite::build(&cli.paths, cli.name.as_deref(), &mut build_errors) {
        Ok(root) => root,
        Err(error) => {
            writeln!(std::io::stderr(), "[ ERROR ] {error:#}")?;
            return Ok(252);
        }
    };
    let selection = Selection {
        include: cli.include.clone(),
        exclude: cli.exclude.clone(),
        tests: cli.test.clone(),
        suites: cli.suite.clone(),
    };
    if let Err(error) = suite::try_filter(&mut root, &selection) {
        writeln!(std::io::stderr(), "[ ERROR ] {error:#}")?;
        return Ok(252);
    }
    if root.test_count() == 0 && !cli.run_empty_suite {
        let mut criteria = Vec::new();
        for tag in &cli.include {
            criteria.push(format!("tag '{tag}'"));
        }
        for tag in &cli.exclude {
            criteria.push(format!("excluding tag '{tag}'"));
        }
        for test in &cli.test {
            criteria.push(format!("test '{test}'"));
        }
        writeln!(
            std::io::stderr(),
            "[ ERROR ] Suite '{}' contains no tests matching {}.",
            root.name,
            if criteria.is_empty() {
                "the selection".to_string()
            } else {
                criteria.join(" and ")
            }
        )?;
        return Ok(252);
    }
    for listener in &cli.listener {
        if !listener.ends_with("LaneGuard") {
            writeln!(
                std::io::stderr(),
                "[ ERROR ] Listener '{listener}' is not available in step-robot."
            )?;
            return Ok(252);
        }
    }
    let output_dir = if cli.output_dir.is_absolute() {
        cli.output_dir.clone()
    } else {
        std::env::current_dir()?.join(&cli.output_dir)
    };
    let output_file =
        (!cli.output.eq_ignore_ascii_case("NONE")).then(|| output_dir.join(&cli.output));
    let options = RunOptions {
        dry_run: cli.dry_run,
        variables: cli.variable.iter().map(|v| pair(v)).collect(),
        metadata: cli.metadata.iter().map(|m| pair(m)).collect(),
        output_dir: output_dir.clone(),
        output_file: output_file.clone(),
        require_ported: cli.require_ported,
        verbose_console: cli.console == "verbose",
    };
    // A first SIGINT or SIGTERM stops gracefully, as in Robot; a second one exits at once.
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        let flag = step_robot::exec::stop_requested().clone();
        signal_hook::flag::register_conditional_shutdown(signal, 253, flag.clone())?;
        signal_hook::flag::register(signal, flag)?;
    }
    let generated = Local::now();
    let mut runner = Runner::new(registry, options);
    if let Some(listener) = cli.listener.iter().find(|l| l.ends_with("LaneGuard")) {
        // Like Robot: a listener that cannot start is reported and the run goes on.
        if let Err(error) = step_robot::libraries::lane_guard::install(&mut runner) {
            eprintln!("[ ERROR ] Taking listener '{listener}' into use failed: {error}");
        }
    }
    // The Explorer's run metadata: the --metadata options, then what the run script's
    // environment says about the product, lane, paths, commit and Actions run.
    let explorer_metadata = step_robot::explorer::run_metadata(
        &cli.metadata.iter().map(|m| pair(m)).collect::<Vec<_>>(),
        |name| std::env::var(name).ok(),
    );
    if let Some(dir) = &cli.explorer {
        let live = step_robot::explorer::Live::start(dir, &root.name, &explorer_metadata)?;
        runner.add_listener(Box::new(LiveExplorer(live)));
    }
    let result = runner.run(&mut root);
    // Python's atexit handler. Left to the thread-local's destructor, the socket's
    // close frame would need rand's thread-local generator, already destroyed at
    // exit, and the process would abort after writing nothing more.
    step_robot::browser::session::stop();
    step_robot::libraries::election_stack::cleanup_imported();
    step_robot::libraries::event_contracts::cleanup_imported();
    step_robot::libraries::shared_events::cleanup_ready();
    step_robot::libraries::scratch::remove_process_root();
    let mut errors: Vec<Message> = build_errors
        .0
        .into_iter()
        .map(|text| Message {
            time: generated,
            level: "ERROR",
            text,
        })
        .collect();
    errors.extend(runner.errors().iter().cloned());
    for error in &errors {
        writeln!(std::io::stderr(), "[ {} ] {}", error.level, error.text)?;
    }
    if let Some(path) = &output_file {
        output::write(path, &result, &errors, &generated)
            .with_context(|| format!("writing {}", path.display()))?;
    }
    if let Some(dir) = &cli.explorer {
        let xml = output::render(&result, &errors, &generated);
        let interrupted =
            step_robot::exec::stop_requested().load(std::sync::atomic::Ordering::SeqCst);
        step_robot::explorer::write_run_of(&xml, dir, &explorer_metadata, interrupted)
            .with_context(|| format!("writing the Explorer data in {}", dir.display()))?;
    }
    // Counts and the exit status are those of the result as Robot reads it back.
    let counts = result.with_suite_teardown_failures().counts();
    let total = counts.pass + counts.fail + counts.skip;
    writeln!(stdout, "{}", "=".repeat(78))?;
    writeln!(
        stdout,
        "{} | {} |\n{total} tests, {} passed, {} failed, {} skipped",
        result.name,
        result.status.as_str(),
        counts.pass,
        counts.fail,
        counts.skip
    )?;
    if let Some(path) = &output_file {
        writeln!(stdout, "Output:  {}", path.display())?;
    }
    if !runner.pending_used.is_empty() {
        writeln!(
            stdout,
            "{} keywords reached by this run are not yet ported to Rust{}",
            runner.pending_used.len(),
            if cli.list_pending {
                ":"
            } else {
                " (list them with --list-pending)."
            }
        )?;
        if cli.list_pending {
            for keyword in &runner.pending_used {
                writeln!(stdout, "  {keyword}")?;
            }
        }
    }
    if cli
        .log
        .as_deref()
        .is_some_and(|log| !log.eq_ignore_ascii_case("NONE"))
        || cli
            .report
            .as_deref()
            .is_some_and(|report| !report.eq_ignore_ascii_case("NONE"))
    {
        writeln!(
            stdout,
            "step-robot writes output.xml only; build HTML views with the Election Test Explorer."
        )?;
    }
    // Errors in the test data: unrecognised sections and settings, imports that
    // failed or are not supported, __init__.robot files, invalid variables.
    let data_errors = errors.iter().filter(|error| error.level == "ERROR").count();
    if cli.require_ported && data_errors > 0 {
        writeln!(
            std::io::stderr(),
            "[ ERROR ] --require-ported: the test data has {data_errors} error{} (listed above).",
            if data_errors == 1 { "" } else { "s" }
        )?;
        return Ok(252);
    }
    if cli.no_status_rc {
        return Ok(0);
    }
    Ok(u8::try_from(counts.fail.min(250)).unwrap_or(250))
}

fn main() -> ExitCode {
    // `step-robot TOOL ARGS...` runs a harness tool (see `step_robot::tools`).
    if let Some(code) = step_robot::tools::dispatch(&std::env::args().collect::<Vec<_>>()) {
        return ExitCode::from(code);
    }
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "[ ERROR ] {error:#}");
            ExitCode::from(255)
        }
    }
}
