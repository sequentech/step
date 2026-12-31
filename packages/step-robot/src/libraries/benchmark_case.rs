// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A benchmark case: the values one Robot case measures, judged when it ends
//! (see [`super::benchmark`]), and the run's benchmark files.
//!
//! The run's cases share one [`Session`] in the process: the history read
//! from `STEP_ROBOT_BENCHMARK_HISTORY`, the metrics judged so far, the first
//! and last calibrations, and the 10,000-ballot tally the 100,000-ballot one's
//! marginal cost is measured from. After each case the session rewrites
//! `benchmarks/run.json`, `benchmarks/history.json` and `benchmarks/summary.md`.
//!
//! Each case requires the metrics of its [`Profile`] ([`Profile::required`]);
//! one it did not measure is `missing` and fails it, unless the case says why
//! it is absent by design ([`Case::excuse`]).
//!
//! The case's memory comes from the samples the run script writes to
//! `benchmarks/memory.tsv` while the lane runs ([`super::benchmark::memory_peaks`]):
//! the driver has no Docker access, so the host samples each service's cgroup
//! and the case reads the samples of its own window when it ends. Every case
//! fails on an OOM kill in its window, or when the sampler stopped before its
//! end; the full tally also judges each service's peak.
//!
//! The same samples hold each service's CPU time: a case calibrates the
//! runner only once the stack has gone idle ([`wait_until_idle`]), before its
//! work and after it, so a stack still busy with the case's work (or with a
//! pull request's regression) never slows a calibration.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value as Json};

use super::benchmark::{
    self, Calibration, Direction, Footprint, Kind, Metric, Rates, Recorded, Rule, Unit, Verdict,
    MIB,
};
use super::benchmark_storage::Store;
use super::journeys::client;
use super::py::assertion;
use crate::exec::Ctx;
use crate::library::Failure;

/// The variable naming the recorded history a run is judged against.
pub const HISTORY_VARIABLE: &str = "STEP_ROBOT_BENCHMARK_HISTORY";
/// The variable naming keys (`product/shape/metric`, comma-separated) whose
/// recorded runs the run drops before judging, so it records a first value
/// of each: a deliberate change of their level accepted without resetting
/// the whole history. The workflow sets it only on a dispatch on the base
/// branch that records (its `accept_benchmark_keys` input).
pub const ACCEPT_VARIABLE: &str = "STEP_ROBOT_BENCHMARK_ACCEPT";
/// The variable saying when the accepting run was created (RFC 3339): only
/// the accepted keys' values recorded before it are dropped, so a re-run of
/// the accepting dispatch keeps the values recorded since. The workflow sets
/// it beside [`ACCEPT_VARIABLE`]; unset (a run on a workstation) every value
/// of the keys is dropped.
pub const ACCEPT_BEFORE_VARIABLE: &str = "STEP_ROBOT_BENCHMARK_ACCEPT_BEFORE";

/// The keys [`ACCEPT_VARIABLE`] names.
fn accepted_keys() -> Vec<String> {
    std::env::var(ACCEPT_VARIABLE)
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_string)
        .collect()
}
/// How long a case waits for the memory sampler to pass its end.
const MEMORY_SAMPLE_WAIT: Duration = Duration::from_secs(10);
/// How many of the sampler's intervals its last sample may lag the case's
/// end before the sampler counts as stopped.
const SAMPLER_LAG_INTERVALS: f64 = 3.0;
/// The CPU the stack's containers may use together, as a share of the
/// runner's cores, for the stack to count as idle ([`idle_threshold`]). A load
/// the stack keeps up through a case lowers both of its calibrations alike, so
/// no drift shows it, and the all-core rate it lowers is a share of the
/// runner's cores: the bound is that share. On CI's four-core runners the
/// idle stack took 0.04 to 0.97 of a core (1% to 24% of the runner) in the
/// 25 calibrations of four plurality lanes (OVCS runs 50506344732 and
/// 50520899163, release 10.1 runs 50506348854 and 50515902206), Windmill's
/// post-tally work most of the top of it: the bound is 1.2 cores there. The top of the idle level sits
/// near it, so CI fails a busy calibration only on the pushes that record
/// runs and warns on pull requests ([`BUSY_VARIABLE`]).
pub const IDLE_SHARE: f64 = 0.30;
/// The most the stack's idle CPU may change between a case's calibrations,
/// as a share of the runner's cores: past it the calibrations measured two
/// different loads beside the runner, not one runner. In the same lanes the
/// level moved by 0 to 0.75 of a core (up to 19% of the runner) when the
/// calibration after the work did not wait for it, and the stack fell back to
/// 0.1 to 0.2 of a core within seconds of the work's end: the calibration after
/// the work waits for the level before it plus this share ([`after_threshold`]),
/// 0.6 of a core there, and a level that never comes back fails the case.
pub const IDLE_CHANGE_SHARE: f64 = 0.15;
/// How far the stack's level may still be falling for the calibration before
/// a case's work to count it settled, as a share of the runner's cores: the
/// level over the last window at most this much under the level over the
/// window before it ([`settled`]). Half of [`IDLE_CHANGE_SHARE`], 0.3 of a
/// core on CI's runners: the previous case's leftover work has finished.
pub const IDLE_SETTLE_SHARE: f64 = IDLE_CHANGE_SHARE / 2.0;
/// The variable that says what a busy calibration does to its case
/// ([`BusyPolicy`]): `fail` (the default, and on CI's pushes, which record
/// runs) or `warn` (CI's pull requests).
pub const BUSY_VARIABLE: &str = "STEP_ROBOT_BENCHMARK_BUSY";

/// What a calibration that found the stack busy (not idle, or busier after
/// the case's work than before it) does to its case. Only that: a missing CPU
/// sample, a slower value, a noisy runner or a missing value fail a case under
/// either policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusyPolicy {
    /// The case fails and records nothing.
    Fail,
    /// The case is judged on its values as measured, and fails only on them;
    /// the busy calibration is a warning (in the log, `run.json`'s case
    /// `warnings` and the summary), and nothing of the case is recorded.
    Warn,
}

impl BusyPolicy {
    /// The policy [`BUSY_VARIABLE`] names: `warn`, or [`BusyPolicy::Fail`]
    /// for anything else (unset included), the stricter one.
    pub fn from_env() -> Self {
        match std::env::var(BUSY_VARIABLE).as_deref() {
            Ok("warn") => BusyPolicy::Warn,
            _ => BusyPolicy::Fail,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            BusyPolicy::Fail => "fail",
            BusyPolicy::Warn => "warn",
        }
    }
}
/// The window the services' CPU is measured over, at least: [`idle_window`].
const IDLE_WINDOW: Duration = Duration::from_secs(5);
/// How many of the sampler's rounds the window spans at least.
const IDLE_WINDOW_ROUNDS: f64 = 4.0;
/// How long a calibration waits for the stack to go idle. A stack that is not
/// idle by then fails the case.
pub const IDLE_WAIT: Duration = Duration::from_secs(180);
/// How long a calibration waits once one of the run has waited [`IDLE_WAIT`]
/// in vain: that stack does not go idle, its cases fail anyway, and three
/// calibrations a case of three minutes each would add up to half an hour to a
/// lane.
pub const IDLE_WAIT_AFTER_BUSY: Duration = Duration::from_secs(20);
/// The variable that makes a missing tool a failure (set by CI): here, CPU
/// samples that cannot say whether the stack was idle.
pub const REQUIRE_TOOLS_VARIABLE: &str = "STEP_E2E_REQUIRE_TOOLS";
/// Windmill's beat reviews the boards every 15 seconds by default on both
/// lines (`review_boards_interval`): that tick advances the key ceremony and
/// the tally and starts the post-tally task, so their times move by up to one
/// tick with no change in the work.
pub const TICK_SECONDS: f64 = 15.0;
/// How often the driver polls a benchmarked task's status (the key ceremony,
/// the tally): the time it measures ends up to one poll after the work did.
pub const POLL_SECONDS: f64 = 1.0;
/// How often `step-cli step import-voters` polls the import's task: the
/// import's time moves by up to one poll with no change in the work.
pub const IMPORT_POLL_SECONDS: f64 = 3.0;
/// The services the run scripts sample (both lines') whose working set grows
/// into what they are let keep, judged against their limit only: PostgreSQL's
/// shared buffers and the page cache it keeps active (700 MiB apart between
/// two OVCS runs of the same work), immudb's in-memory index and page cache
/// (929 to 1,050 MiB in three 10.1 runs), Keycloak's JVM heap, which it
/// collects when it likes, and Windmill, whose workers' allocations moved its
/// peak from 807 to 998 MiB over three OVCS runs of the same work (24%, more
/// than the spread a process's peak may move by without failing), and harvest,
/// whose peak moved from 115 to 201 MiB over runs of the same work on one host.
const ELASTIC: &[&str] = &[
    "postgres",
    "postgres-b4v6",
    "postgres-b3",
    "immudb",
    "keycloak",
    "windmill",
    "harvest",
];

/// Metric names.
pub mod metrics {
    pub const VOTER_IMPORT: &str = "voter_import_seconds";
    pub const BALLOT_BOX_FILL: &str = "ballot_box_fill_seconds";
    pub const KEY_CEREMONY: &str = "key_ceremony_seconds";
    pub const TALLY: &str = "tally_seconds";
    pub const TALLY_PER_BALLOT: &str = "tally_ms_per_ballot";
    pub const TALLY_MARGINAL: &str = "tally_marginal_ms_per_ballot";
    pub const MIXING: &str = "mixing_ms_per_ballot";
    pub const DECRYPTION: &str = "decryption_ms_per_ballot";
    pub const RESULTS: &str = "results_ms_per_ballot";
    pub const RESULTS_DOCUMENTS: &str = "results_documents_seconds";
    pub const CASTS_PER_SECOND: &str = "casts_per_second";
    pub const CAST_P50: &str = "cast_p50_ms";
    pub const CAST_P99: &str = "cast_p99_ms";
    pub const LOGIN_P50: &str = "login_p50_ms";
}

/// What a benchmark case measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// Votes per second: casts under load, their latency and their storage.
    CastLoad,
    /// The 10,000-ballot tally the 100,000-ballot one's marginal cost is measured from.
    ScalingTally,
    /// The 100,000-ballot run: every stage, the tally's phases, storage and memory.
    FullTally,
}

impl Profile {
    /// The profile a case names.
    ///
    /// # Errors
    /// An unknown name.
    pub fn parse(name: &str) -> Result<Self, Failure> {
        match name {
            "cast load" => Ok(Profile::CastLoad),
            "scaling tally" => Ok(Profile::ScalingTally),
            "full tally" => Ok(Profile::FullTally),
            other => Err(Failure::fail(format!(
                "Unknown benchmark {other:?}: expected cast load, scaling tally or full tally"
            ))),
        }
    }

    /// Whether the profile measures `metric`.
    pub fn measures(self, metric: &str) -> bool {
        use metrics::*;
        let storage = |store: Store| metric == store.metric();
        match self {
            Profile::CastLoad => {
                [CASTS_PER_SECOND, CAST_P50, CAST_P99, LOGIN_P50].contains(&metric)
                    || storage(Store::BallotBox)
                    || storage(Store::ElectoralLog)
            }
            Profile::ScalingTally => [TALLY, TALLY_PER_BALLOT].contains(&metric),
            Profile::FullTally => {
                [
                    VOTER_IMPORT,
                    BALLOT_BOX_FILL,
                    KEY_CEREMONY,
                    TALLY,
                    TALLY_PER_BALLOT,
                    TALLY_MARGINAL,
                    MIXING,
                    DECRYPTION,
                    RESULTS,
                    RESULTS_DOCUMENTS,
                ]
                .contains(&metric)
                    || storage(Store::BallotBox)
                    || storage(Store::BulletinBoard)
                    || metric.starts_with(benchmark::MEMORY_PREFIX)
            }
        }
    }

    /// The metrics a case of this profile must measure on `product`, besides
    /// the full tally's memory (one per limited service the sampler watches).
    ///
    /// Absent by design, so not required: the tally's phases, each seen only
    /// when the executions the tally appends show it (OVCS's never show the
    /// decryption apart from the mixing, release 10.1's never the results);
    /// on release 10.1, the electoral log, which immudb keeps and no store of
    /// the overlay names, and the results documents' time, which is part of
    /// the tally's (its tally stores them before it reports success).
    pub fn required(self, product: &str) -> Vec<&'static str> {
        use metrics::*;
        let ovcs = product == super::product::OVCS;
        match self {
            Profile::CastLoad => {
                let mut required = vec![
                    CASTS_PER_SECOND,
                    CAST_P50,
                    CAST_P99,
                    LOGIN_P50,
                    Store::BallotBox.metric(),
                ];
                if ovcs {
                    required.push(Store::ElectoralLog.metric());
                }
                required
            }
            Profile::ScalingTally => vec![TALLY, TALLY_PER_BALLOT],
            Profile::FullTally => {
                let mut required = vec![
                    VOTER_IMPORT,
                    BALLOT_BOX_FILL,
                    KEY_CEREMONY,
                    TALLY,
                    TALLY_PER_BALLOT,
                    TALLY_MARGINAL,
                    Store::BallotBox.metric(),
                    Store::BulletinBoard.metric(),
                ];
                if ovcs {
                    required.push(RESULTS_DOCUMENTS);
                }
                required
            }
        }
    }

    /// Whether this profile reports `metric` without judging it: values too
    /// noisy on a shared runner to fail a pull request (the p99 of a minute's
    /// casts, the fill and the import on uncapped services, the load's few
    /// thousand ballots' storage), and the tally's time per ballot, which
    /// [`metrics::TALLY`] and [`metrics::TALLY_MARGINAL`] judge.
    pub fn reports_only(self, metric: &str) -> bool {
        use metrics::*;
        [
            CAST_P99,
            LOGIN_P50,
            BALLOT_BOX_FILL,
            VOTER_IMPORT,
            TALLY_PER_BALLOT,
        ]
        .contains(&metric)
            || (self == Profile::CastLoad
                && [Store::BallotBox.metric(), Store::ElectoralLog.metric()].contains(&metric))
    }
}

/// The definition of a metric a case did not measure, for its `missing` entry.
fn placeholder(name: &str) -> Metric {
    use metrics::*;
    let multi = Kind::Normalised(benchmark::Calibration::MultiCore);
    let single = Kind::Normalised(benchmark::Calibration::SingleCore);
    let (unit, direction, kind) = match name {
        CASTS_PER_SECOND => (Unit::BallotsPerSecond, Direction::Higher, multi),
        CAST_P50 | CAST_P99 | LOGIN_P50 => (Unit::Milliseconds, Direction::Lower, multi),
        VOTER_IMPORT | BALLOT_BOX_FILL => (Unit::Seconds, Direction::Lower, multi),
        KEY_CEREMONY | TALLY | RESULTS_DOCUMENTS => (Unit::Seconds, Direction::Lower, single),
        name if name.starts_with(benchmark::MEMORY_PREFIX) => {
            (Unit::Mebibytes, Direction::Lower, Kind::Absolute)
        }
        name if name.ends_with("_bytes_per_ballot") => {
            (Unit::Bytes, Direction::Lower, Kind::Absolute)
        }
        _ => (Unit::Milliseconds, Direction::Lower, single),
    };
    Metric::new(name, unit, direction, kind, Rule::ReportOnly)
}

/// Unix time in milliseconds.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// A tally a case measured: its time, its ballots and the mean single-core
/// calibration of its case.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tallied {
    pub seconds: f64,
    pub ballots: i64,
    pub calibration: f64,
}

/// The marginal cost of a ballot between two tallies of one run, in ms per
/// ballot, and the slack its judgement allows: each tally ends on a tick of
/// Windmill's beat, seen at the driver's next poll, so their difference moves
/// by up to two ticks and two polls.
///
/// The smaller tally's time is scaled to the larger's calibration first. Its
/// fixed costs (the ceremonies' rounds, the ticks, the results) cancel out,
/// so the marginal cost moves with the work per ballot: unlike the larger
/// tally's time per ballot held to a multiple of the smaller's, which those
/// fixed costs keep far below any bound, it can fail.
pub fn marginal(smaller: &Tallied, larger: &Tallied) -> Option<(f64, f64)> {
    let ballots = larger.ballots.checked_sub(smaller.ballots)?;
    if ballots <= 0 || smaller.calibration <= 0.0 || larger.calibration <= 0.0 {
        return None;
    }
    let smaller_seconds = smaller.seconds * smaller.calibration / larger.calibration;
    let per_ballot = |seconds: f64| seconds * 1000.0 / ballots as f64;
    Some((
        per_ballot(larger.seconds - smaller_seconds),
        per_ballot(2.0 * (TICK_SECONDS + POLL_SECONDS)),
    ))
}

/// How a calibration waited for the stack to go idle.
#[derive(Clone, Debug, PartialEq)]
pub struct Quiet {
    /// How long it waited.
    pub waited: Duration,
    /// Whether the stack was idle when it stopped waiting; `None` when no CPU
    /// samples said (no sampler, or one without cgroup CPU files).
    pub idle: Option<bool>,
    /// The stack's CPU when it stopped waiting, in cores.
    pub cores: Option<f64>,
    /// The bound it waited for, in cores ([`idle_threshold`]).
    pub threshold: f64,
    /// The busiest containers when it stopped waiting, busiest first, in cores.
    pub busiest: Vec<(String, f64)>,
    /// The listed containers with no numeric CPU sample over its window
    /// ([`benchmark::Busy::unknown`]): their CPU is not in `cores`.
    pub unknown: Vec<String>,
}

/// How many of the busiest containers a wait names.
const BUSIEST_NAMED: usize = 3;

/// `cores` rounded for the files.
fn rounded(cores: f64) -> Option<f64> {
    cores.is_finite().then(|| (cores * 1000.0).round() / 1000.0)
}

impl Quiet {
    /// A wait that did not happen, for tests and empty cases.
    fn none() -> Self {
        Self {
            waited: Duration::ZERO,
            idle: None,
            cores: None,
            threshold: idle_threshold(runner_cores()),
            busiest: Vec::new(),
            unknown: Vec::new(),
        }
    }

    fn to_json(&self) -> Json {
        json!({
            "waited_seconds": (self.waited.as_secs_f64() * 10.0).round() / 10.0,
            "idle": self.idle,
            "cores": self.cores.and_then(rounded),
            "threshold": rounded(self.threshold),
            "busiest": self.busiest.iter()
                .map(|(service, cores)| json!({"service": service, "cores": rounded(*cores)}))
                .collect::<Vec<_>>(),
            "unknown": self.unknown,
        })
    }

    /// The busiest containers, as `windmill 1.20, postgres 0.31`.
    fn busiest_text(&self) -> String {
        self.busiest
            .iter()
            .map(|(service, cores)| {
                if cores.is_finite() {
                    format!("{service} {cores:.2}")
                } else {
                    format!("{service} restarted")
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn describe(&self) -> String {
        let unknown = if self.unknown.is_empty() {
            String::new()
        } else {
            format!("; no CPU sample of {}", self.unknown.join(", "))
        };
        format!("{}{unknown}", self.describe_cores())
    }

    fn describe_cores(&self) -> String {
        let waited = self.waited.as_secs_f64();
        let bound = self.threshold;
        match (self.idle, self.cores) {
            (None, _) => "no CPU samples said whether the stack was idle".to_string(),
            (Some(true), Some(cores)) => format!(
                "the stack was idle after {waited:.0} s ({cores:.2} cores, under {bound:.2})"
            ),
            (Some(false), cores) => format!(
                "the stack was still busy after {waited:.0} s ({} against {bound:.2} allowed; \
                 busiest: {})",
                cores.map_or("CPU unknown".to_string(), |cores| format!(
                    "{cores:.2} cores"
                )),
                self.busiest_text()
            ),
            (Some(true), None) => format!("the stack was idle after {waited:.0} s"),
        }
    }

    /// Why this wait found the stack busy, or `None`: a stack that never went
    /// idle. Only this (and a level that rose, [`idle_change`]) the
    /// [`BusyPolicy`] may turn into a warning.
    pub fn busy(&self, when: &str) -> Option<String> {
        (self.idle == Some(false)).then(|| {
            format!(
                "The stack did not go idle {when}: {}. A calibration of a busy stack does not \
                 measure the runner, and a stack that stays busy (a task left spinning) is a \
                 regression of its own.",
                self.describe()
            )
        })
    }

    /// Why this wait cannot say whether the stack was idle, failing its case
    /// under any [`BusyPolicy`], or `None`: with `require_samples` (as CI
    /// sets), no CPU samples, or none of a listed container.
    pub fn unsampled(&self, when: &str, require_samples: bool) -> Option<String> {
        match self.idle {
            None if require_samples => Some(format!(
                "No CPU samples said whether the stack was idle {when} ({REQUIRE_TOOLS_VARIABLE}=1 \
                 requires them: the run script samples every container's cgroup CPU time)."
            )),
            // Busy or idle: a container without a sample could hide the stack's level either
            // way, and a wait that timed out busy only warns on a pull request.
            Some(_) if require_samples && !self.unknown.is_empty() => Some(format!(
                "No CPU sample of {} said whether it was idle {when}: its cgroup was not \
                 resolved, its container was recreated, or it was not running when the sampler \
                 started ({REQUIRE_TOOLS_VARIABLE}=1 requires a sample of every container).",
                self.unknown.join(", ")
            )),
            _ => None,
        }
    }

    /// Every reason this wait fails its case under [`BusyPolicy::Fail`].
    #[cfg(test)]
    pub fn failure(&self, when: &str, require_samples: bool) -> Option<String> {
        self.busy(when)
            .or_else(|| self.unsampled(when, require_samples))
    }
}

/// The CPU the stack may use, in cores, to count as idle on a runner of
/// `cores` cores: [`IDLE_SHARE`] of them.
pub fn idle_threshold(cores: usize) -> f64 {
    IDLE_SHARE * cores.max(1) as f64
}

/// The runner's cores, as the driver sees them (four in the tests, as CI's runner).
fn runner_cores() -> usize {
    if cfg!(test) {
        return 4;
    }
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

/// The rates a calibration on a stack using `stack` cores of a runner of
/// `cores` cores measured, as on the cores the stack left free: the all-core
/// rate times `cores / (cores - stack)`, the stack's share no more than the
/// idle bound ([`idle_threshold`]). The one-core rate is the runner's own: a
/// stack within the bound leaves the one signing thread a core of its own.
///
/// Without it a steady load the stack keeps up at both calibrations lowers
/// the all-core rate the history's values are scaled to, and lets a slower
/// value through: at 1.2 of four cores the casts per second could drop by
/// 1 - 0.7 x 0.85 = 40% within a 15% tolerance.
pub fn free_rates(rates: &Rates, stack: Option<f64>, cores: usize) -> Rates {
    let cores = cores.max(1) as f64;
    let stack = stack
        .filter(|stack| stack.is_finite())
        .unwrap_or(0.0)
        .clamp(0.0, IDLE_SHARE * cores);
    Rates {
        single: rates.single,
        multi: rates.multi * cores / (cores - stack),
    }
}

/// What the run's waits for the idle stack know so far.
#[derive(Default)]
struct IdleState {
    /// Whether the run's last wait timed out: the next ones wait less.
    timed_out: bool,
}

static IDLE_STATE: Mutex<IdleState> = Mutex::new(IdleState { timed_out: false });

/// Whether CI requires every tool (`STEP_E2E_REQUIRE_TOOLS=1`).
fn require_tools() -> bool {
    std::env::var(REQUIRE_TOOLS_VARIABLE).is_ok_and(|value| value == "1")
}

/// Waits until the stack's containers (every container the run script
/// samples) have used less than [`idle_threshold`] together over the last
/// [`idle_window`], at most [`IDLE_WAIT`] ([`IDLE_WAIT_AFTER_BUSY`] while
/// the run's last wait timed out); at once when the samples hold no CPU time
/// or the sampler stopped. With `require_samples` it also waits for a sample
/// of every listed container.
pub fn wait_until_idle() -> Quiet {
    wait_until_idle_under(idle_threshold(runner_cores()), None)
}

/// [`wait_until_idle`] for the stack to use less than `threshold` cores, and
/// with `settle` its level to have stopped falling by more than that many
/// cores ([`settled`]).
fn wait_until_idle_under(threshold: f64, settle: Option<f64>) -> Quiet {
    let timed_out = IDLE_STATE.lock().is_ok_and(|state| state.timed_out);
    let limit = idle_limit(timed_out);
    let quiet = wait_for(threshold, limit, require_tools(), settle);
    // A wait that timed out shortens the next ones; one that found the stack
    // idle again gives them back their full wait.
    if let (Some(idle), Ok(mut state)) = (quiet.idle, IDLE_STATE.lock()) {
        state.timed_out = !idle;
    }
    quiet
}

/// How long a wait may take: [`IDLE_WAIT`], or [`IDLE_WAIT_AFTER_BUSY`] once
/// a wait of the run timed out (a second and half a second in the tests).
fn idle_limit(timed_out: bool) -> Duration {
    if cfg!(test) {
        return Duration::from_millis(if timed_out { 500 } else { 1000 });
    }
    if timed_out {
        IDLE_WAIT_AFTER_BUSY
    } else {
        IDLE_WAIT
    }
}

fn wait_for(threshold: f64, limit: Duration, require_samples: bool, settle: Option<f64>) -> Quiet {
    let path = directory().join(benchmark::MEMORY_FILE);
    let started = Instant::now();
    let quiet = |idle: Option<bool>, busy: Option<benchmark::Busy>| Quiet {
        waited: started.elapsed(),
        idle,
        cores: busy.as_ref().map(|busy| busy.cores),
        threshold,
        unknown: busy
            .as_ref()
            .map(|busy| busy.unknown.clone())
            .unwrap_or_default(),
        busiest: busy
            .map(|busy| busy.services.into_iter().take(BUSIEST_NAMED).collect())
            .unwrap_or_default(),
    };
    loop {
        let samples = std::fs::read_to_string(&path).unwrap_or_default();
        let now = now_ms();
        let lag = sampler_lag_ms(&samples);
        let window = idle_window(&samples);
        let stopped = benchmark::last_sample_ms(&samples)
            .is_none_or(|last| last.saturating_add(lag + window) < now);
        // No CPU samples, or a sampler that stopped (the case fails on it): no wait.
        if !benchmark::has_cpu_samples(&samples) || stopped {
            return quiet(None, None);
        }
        let busy = benchmark::busy_cores(&samples, now.saturating_sub(window), now, window / 2);
        let known = |busy: &benchmark::Busy| !require_samples || busy.unknown.is_empty();
        let steady = settle.is_none_or(|settle| settled(&samples, now, window, settle));
        if steady
            && busy
                .as_ref()
                .is_some_and(|busy| busy.cores < threshold && known(busy))
        {
            return quiet(Some(true), busy);
        }
        // Time is up: idle by the containers it knows, which fails on the
        // others (Quiet::unsampled), or busy; a level still falling is idle.
        if started.elapsed() >= limit {
            let idle = busy.as_ref().is_some_and(|busy| busy.cores < threshold);
            return quiet(Some(idle), busy);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The bound a calibration after a case's work waits for on a runner of
/// `cores` cores: the idle bound, and no more than [`IDLE_CHANGE_SHARE`] of the
/// cores above the level the calibration before it found (`before`).
fn after_threshold(before: &Quiet, cores: usize) -> f64 {
    let bound = idle_threshold(cores);
    match before.cores {
        Some(level) if level.is_finite() => {
            bound.min(level + IDLE_CHANGE_SHARE * cores.max(1) as f64)
        }
        _ => bound,
    }
}

/// Whether the stack's level has stopped falling at `now`: its CPU over the
/// last `window` ms is at most `settle` cores under its CPU over the window
/// before it (or there is no window before it to compare with), so the work
/// of a previous case no longer winds down under a calibration.
pub fn settled(samples: &str, now: u64, window: u64, settle: f64) -> bool {
    let level = |end: u64| {
        benchmark::busy_cores(samples, end.saturating_sub(window), end, window / 2)
            .map(|busy| busy.cores)
    };
    match (level(now.saturating_sub(window)), level(now)) {
        (Some(before), Some(now)) => before - now <= settle,
        _ => true,
    }
}

/// Why the calibrations a case is judged with were beside a busy stack, and
/// which of them.
#[derive(Debug, Default, PartialEq)]
struct Busy {
    reasons: Vec<String>,
    /// The calibration before the work was beside a busy stack.
    before: bool,
    /// The calibration after the work was, or the stack's idle level rose to it.
    after: bool,
}

impl Busy {
    /// Whether a drift past the bound only warns under [`BusyPolicy::Warn`]:
    /// when the stack was busy before the work alone, the calibration before
    /// the work is the one it disturbed (of either rate), and the work then
    /// ended its level. A stack still busy after the work (a task left
    /// spinning), or on both sides of it, fails the case as too noisy in
    /// either mode.
    fn excuses_drift(&self) -> bool {
        self.before && !self.after
    }
}

/// Why the calibrations a case is judged with were beside a busy stack: one
/// that did not go idle, one the stack was busy during, or a level that rose
/// between them. `waits` are a case's calibrations in order, each with when it
/// was taken; only the first (before the work) and the last are judged with:
/// a first calibration after the work that was taken again gives no reason.
fn busy_reasons(waits: &[(&Calibrated, &str)]) -> Busy {
    let (Some(before), Some(after)) = (waits.first(), waits.last()) else {
        return Busy::default();
    };
    let busy = |(calibrated, when): &(&Calibrated, &str)| {
        calibrated
            .quiet
            .busy(when)
            .or_else(|| calibrated.busy_during(when))
    };
    let before_reason = busy(before);
    let mut after_reasons: Vec<String> = busy(after).into_iter().collect();
    after_reasons.extend(idle_change(&before.0.quiet, &after.0.quiet, runner_cores()));
    Busy {
        before: before_reason.is_some(),
        after: !after_reasons.is_empty(),
        reasons: before_reason.into_iter().chain(after_reasons).collect(),
    }
}

/// Why the calibrations a case is judged with cannot say whether the stack
/// was idle, failing it under any [`BusyPolicy`]: `waits` as for
/// [`busy_reasons`], whose first calibration after the work, taken again, is
/// not judged with and gives no reason.
fn unsampled_reasons(waits: &[(&Calibrated, &str)], require_samples: bool) -> Vec<String> {
    let judged_with = match waits {
        [] => Vec::new(),
        [only] => vec![only],
        [first, .., last] => vec![first, last],
    };
    judged_with
        .into_iter()
        .flat_map(|(calibrated, when)| {
            calibrated
                .quiet
                .unsampled(when, require_samples)
                .into_iter()
                .chain(calibrated.unsampled(when, require_samples))
        })
        .collect()
}

/// Why the stack was busier after a case's work than before it on a runner
/// of `cores` cores, or `None`: its idle level rose by more than
/// [`IDLE_CHANGE_SHARE`] of the cores. A level that fell is no reason: the
/// work the case left is gone, and the calibration after it saw more of the
/// runner, not less.
fn idle_change(before: &Quiet, after: &Quiet, cores: usize) -> Option<String> {
    let (Some(from), Some(to)) = (before.cores, after.cores) else {
        return None;
    };
    let bound = IDLE_CHANGE_SHARE * cores.max(1) as f64;
    let rise = to - from;
    (rise > bound || rise.is_nan()).then(|| {
        format!(
            "The idle stack's CPU rose from {from:.2} to {to:.2} cores between the case's \
             calibrations, more than {bound:.2} ({:.0}% of the runner's {cores} cores): the \
             case left work running beside its calibration after it.",
            IDLE_CHANGE_SHARE * 100.0
        )
    })
}

/// The window the stack's CPU is measured over, in ms: [`IDLE_WINDOW`], or
/// four of the sampler's rounds when they are further apart
/// ([`benchmark::sample_spacing`]), so that it always holds samples at least
/// half of it apart.
fn idle_window(samples: &str) -> u64 {
    let rounds = (benchmark::sample_spacing(samples) * IDLE_WINDOW_ROUNDS * 1000.0) as u64;
    u64::try_from(IDLE_WINDOW.as_millis())
        .unwrap_or(u64::MAX)
        .max(rounds)
}

/// How far the sampler's last sample may lag before it counts as stopped, in
/// ms: [`SAMPLER_LAG_INTERVALS`] of the spacing its rounds show
/// ([`benchmark::sample_spacing`]).
fn sampler_lag_ms(samples: &str) -> u64 {
    (benchmark::sample_spacing(samples) * SAMPLER_LAG_INTERVALS * 1000.0) as u64
}

/// A calibration on a quiet host: the wait for the idle stack, then both rates.
#[derive(Clone, Debug, PartialEq)]
pub struct Calibrated {
    pub quiet: Quiet,
    pub rates: Rates,
    /// The stack's CPU while the rates were measured, in cores (the driver,
    /// which signs, is not one of the containers the sampler watches); `None`
    /// without samples of that time.
    pub during: Option<f64>,
    /// Each all-core round's rate and the stack's CPU during that round.
    pub rounds: Vec<RoundLevel>,
}

/// An all-core calibration round's rate and the stack's CPU during it, in
/// cores; `None` without samples of the round. `gap_ms` is the widest
/// interval between the samples an end of the round was interpolated
/// between ([`benchmark::SpanLevel`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundLevel {
    pub rate: f64,
    pub stack: Option<f64>,
    pub gap_ms: u64,
}

/// How far apart the sampler's samples on either side of an all-core round's
/// start or end are at most in its usual rounds, in ms: with every core
/// signing they are up to 1.4 s apart. A round interpolated across a wider
/// gap is said ([`Calibrated::round_notes`]).
pub const ROUND_SAMPLE_GAP_MS: u64 = 3_000;

/// How far apart those samples may be at all, in ms: across a gap of up to two
/// rounds the cumulative CPU time still spreads the gap's CPU over the rounds
/// on either side of it by their share of its time. The rounds run back to
/// back, so dropping a round at a gap over [`ROUND_SAMPLE_GAP_MS`] dropped both
/// rounds it lies between, and with one left the case failed.
pub const ROUND_SAMPLE_MAX_GAP_MS: u64 = 10_000;

/// How many all-core rounds with a level a calibration needs once one of its
/// rounds has none ([`Calibrated::levelled_rounds`]).
pub const MIN_LEVELLED_ROUNDS: usize = 2;

/// Each of `rounds` with the stack's CPU during it, from `samples`: its CPU
/// time interpolated at the round's start and end ([`benchmark::cores_between`]).
/// The CPU between the samples within the round over the time between them
/// read a one-second burst between samples 2.2 s apart at twice its share, and
/// the best of the rounds then took the round it inflated.
pub fn round_levels(samples: &str, rounds: &[benchmark::Round]) -> Vec<RoundLevel> {
    rounds
        .iter()
        .map(|round| {
            let level = benchmark::cores_between(
                samples,
                round.start_ms,
                round.end_ms,
                ROUND_SAMPLE_MAX_GAP_MS,
            );
            RoundLevel {
                rate: round.rate,
                stack: level.map(|level| level.cores),
                gap_ms: level.map_or(0, |level| level.gap_ms),
            }
        })
        .collect()
}

impl Calibrated {
    /// The stack's CPU beside this calibration, in cores: its level while the
    /// rates were measured, or without samples of that time its level when the
    /// wait ended. A level still falling when the wait ended (the work after a
    /// case winding down) would correct the rate for a load that was gone.
    pub fn stack(&self) -> Option<f64> {
        self.during.or(self.quiet.cores)
    }

    /// The rates as on the cores the stack left free ([`free_rates`]): each
    /// all-core round corrected by the stack's level during that round, the
    /// best corrected round counting. The stack's level over the whole
    /// calibration paired with the fastest round would over-correct a round
    /// taken while a bursty stack paused. Without a level for every round,
    /// the fastest round corrected by [`Calibrated::stack`] (CI fails on that:
    /// [`Calibrated::unsampled`]).
    pub fn free(&self) -> Rates {
        let cores = runner_cores();
        match self.corrected_rounds(cores) {
            Some(multi) => Rates {
                single: self.rates.single,
                multi,
            },
            None => free_rates(&self.rates, self.stack(), cores),
        }
    }

    /// The all-core rounds with a level, or `None` when too few have one: a
    /// round without one (a sampler's gap at its edge) is dropped while at
    /// least [`MIN_LEVELLED_ROUNDS`] others have one, and a calibration with
    /// fewer (or without rounds) has no correction round by round.
    fn levelled_rounds(&self) -> Option<Vec<(&RoundLevel, f64)>> {
        let levelled: Vec<(&RoundLevel, f64)> = self
            .rounds
            .iter()
            .filter_map(|round| Some((round, round.stack?)))
            .collect();
        let enough = !levelled.is_empty()
            && (levelled.len() == self.rounds.len() || levelled.len() >= MIN_LEVELLED_ROUNDS);
        enough.then_some(levelled)
    }

    /// What this calibration's rounds leave out or spread, said as warnings
    /// `when` it was taken: a round dropped for want of samples on both sides
    /// of an end (while enough others have a level), and a round whose level
    /// spread a gap in the sampler's rounds wider than [`ROUND_SAMPLE_GAP_MS`].
    pub fn round_notes(&self, when: &str) -> Vec<String> {
        let mut notes = Vec::new();
        let enough = self.levelled_rounds().is_some();
        for (index, round) in self.rounds.iter().enumerate() {
            let number = index + 1;
            if round.stack.is_none() && enough {
                notes.push(format!(
                    "All-core calibration round {number} {when} had no samples of the stack on \
                     both sides of an end: it was dropped, and the rate taken from the rounds \
                     with a level."
                ));
            } else if round.stack.is_some() && round.gap_ms > ROUND_SAMPLE_GAP_MS {
                notes.push(format!(
                    "All-core calibration round {number} {when} ended in a gap of {:.1} s in the \
                     sampler's rounds: its level spreads the CPU of the gap over it by its share \
                     of the gap's time.",
                    round.gap_ms as f64 / 1000.0
                ));
            }
        }
        notes
    }

    /// Whether a round with a level spread a gap in the sampler's rounds wider
    /// than [`ROUND_SAMPLE_GAP_MS`]. Its level may carry part of a burst that
    /// fell outside the round, overstating the cores free and so the rate
    /// (review round 13, 1): the case is judged, and nothing of it recorded.
    pub fn spreads_a_gap(&self) -> bool {
        self.rounds
            .iter()
            .any(|round| round.stack.is_some() && round.gap_ms > ROUND_SAMPLE_GAP_MS)
    }

    /// The best all-core round with a level ([`Calibrated::levelled_rounds`])
    /// on the cores the stack left free during it, or `None` without enough.
    fn corrected_rounds(&self, cores: usize) -> Option<f64> {
        self.levelled_rounds().map(|levelled| {
            levelled
                .into_iter()
                .map(|(round, stack)| {
                    let measured = Rates {
                        single: self.rates.single,
                        multi: round.rate,
                    };
                    free_rates(&measured, Some(stack), cores).multi
                })
                .fold(0.0, f64::max)
        })
    }

    /// Whether the all-core rate was corrected round by round: every round, or
    /// at least [`MIN_LEVELLED_ROUNDS`] of them, had the stack's level during it
    /// ([`Calibrated::levelled_rounds`]). The history's all-core values are marked so
    /// ([`benchmark::STACK_CORRECTION`]), and only those are compared with it.
    pub fn corrected_per_round(&self) -> bool {
        self.corrected_rounds(runner_cores()).is_some()
    }

    /// The all-core rate that counted, as measured, and the stack's cores
    /// beside it: the best corrected round's, or the fastest round's and
    /// [`Calibrated::stack`].
    pub fn counted_multi(&self) -> (f64, Option<f64>) {
        let cores = runner_cores();
        if let Some(levelled) = self.levelled_rounds() {
            let corrected = |round: &RoundLevel, stack: f64| {
                let measured = Rates {
                    single: self.rates.single,
                    multi: round.rate,
                };
                free_rates(&measured, Some(stack), cores).multi
            };
            if let Some((best, stack)) = levelled
                .into_iter()
                .max_by(|(a, x), (b, y)| corrected(a, *x).total_cmp(&corrected(b, *y)))
            {
                return (best.rate, Some(stack));
            }
        }
        (self.rates.multi, self.stack())
    }

    /// Why this calibration fails with `require_samples` (as CI), or `None`:
    /// no samples said what the stack used while the rates were measured, or
    /// during each all-core round. Without them the stack's level when the
    /// wait ended stood in for it unsaid.
    pub fn unsampled(&self, when: &str, require_samples: bool) -> Option<String> {
        if !require_samples {
            return None;
        }
        let missing = if self.during.is_none() {
            "while the runner was calibrated"
        } else if self.corrected_rounds(runner_cores()).is_none() {
            "during enough of the runner's all-core calibration rounds (all, or two at least: \
             a sampler that stalls through more is a runner too noisy to calibrate on)"
        } else {
            return None;
        };
        Some(format!(
            "No CPU samples said what the stack used {missing} {when} \
             ({REQUIRE_TOOLS_VARIABLE}=1 requires them): the all-core rate cannot be taken on the \
             cores the stack left free, nor the calibration known to be beside an idle stack."
        ))
    }

    /// Why the stack was busy while the rates were measured, or `None`: it
    /// used more than the idle bound then, though it was idle before.
    pub fn busy_during(&self, when: &str) -> Option<String> {
        let bound = idle_threshold(runner_cores());
        let during = self
            .during
            .filter(|during| *during >= bound || during.is_nan())?;
        Some(format!(
            "The stack used {during:.2} cores while the runner was calibrated {when}, more than \
             the {bound:.2} it may use idle: the calibration measured the runner beside a busy \
             stack."
        ))
    }

    /// A calibration before a case's work: it waits for the stack to be idle
    /// and its level settled ([`settled`]), so leftover work of the previous
    /// case does not raise the level the calibration after the work is held to.
    fn measure() -> Self {
        let cores = runner_cores();
        Self::measure_under(
            idle_threshold(cores),
            Some(IDLE_SETTLE_SHARE * cores as f64),
        )
    }

    /// A calibration after a case's work, whose calibration before it found
    /// the stack at `before`: it waits for the stack to be idle and within
    /// [`IDLE_CHANGE_SHARE`] of the runner's cores of that level
    /// ([`after_threshold`]), so the work a case leaves behind is waited out
    /// rather than calibrated beside.
    fn measure_after(before: &Quiet) -> Self {
        Self::measure_under(after_threshold(before, runner_cores()), None)
    }

    fn measure_under(threshold: f64, settle: Option<f64>) -> Self {
        let quiet = wait_until_idle_under(threshold, settle);
        let started = now_ms();
        let (rates, rounds) = measure_rates();
        let ended = now_ms();
        let path = directory().join(benchmark::MEMORY_FILE);
        // The tests' rates take no time: their one all-core round is the three seconds
        // before they were given, which their samples hold already.
        let samples = if cfg!(test) && ended.saturating_sub(started) < 1000 {
            std::fs::read_to_string(&path).unwrap_or_default()
        } else {
            samples_past(&path, ended)
        };
        let started = rounds
            .iter()
            .map(|round| round.start_ms)
            .fold(started, u64::min);
        Self {
            quiet,
            rates,
            during: stack_over(&samples, started, ended, ended.saturating_sub(started) / 2),
            rounds: round_levels(&samples, &rounds),
        }
    }
}

/// The stack's CPU between `start_ms` and `end_ms` in `samples`, in cores;
/// `None` for a span under a second or without samples over `min_span_ms`
/// of it.
fn stack_over(samples: &str, start_ms: u64, end_ms: u64, min_span_ms: u64) -> Option<f64> {
    if end_ms.saturating_sub(start_ms) < 1000 {
        return None;
    }
    benchmark::busy_cores(samples, start_ms, end_ms, min_span_ms).map(|busy| busy.cores)
}

/// Rates the tests give instead of measuring, in order.
#[cfg(test)]
static FAKE_RATES: Mutex<std::collections::VecDeque<Rates>> =
    Mutex::new(std::collections::VecDeque::new());

fn measure_rates() -> (Rates, Vec<benchmark::Round>) {
    #[cfg(test)]
    if let Some(rates) = FAKE_RATES.lock().ok().and_then(|mut fake| fake.pop_front()) {
        let end_ms = now_ms();
        let round = benchmark::Round {
            start_ms: end_ms.saturating_sub(3_000),
            end_ms,
            rate: rates.multi,
        };
        return (rates, vec![round]);
    }
    Rates::measure_rounds()
}

/// One benchmark case in progress.
pub struct Case {
    pub profile: Profile,
    name: String,
    started_ms: u64,
    before: Calibrated,
    values: Vec<(Metric, f64)>,
    /// The tally the case measured: seconds and ballots.
    tallied: Option<(f64, i64)>,
    /// Required metrics absent by design in this run, with why.
    excused: Vec<(String, String)>,
    /// Required metrics this run could not measure, with why (e.g. the
    /// marginal cost when the 10,000-ballot case did not finish).
    unmeasured: Vec<(String, String)>,
    /// The memory metrics the case requires: one per limited service sampled.
    required_memory: Vec<String>,
    /// What fails the case besides its metrics, e.g. refused casts. A case
    /// with any measured something other than what it meant to: its values
    /// are judged and shown, and never recorded.
    failures: Vec<String>,
    /// Whether a calibration of a busy stack only warned ([`BusyPolicy::Warn`]),
    /// a calibration used spread a sampler gap ([`Calibrated::spreads_a_gap`]),
    /// or the case's marginal cost was measured from such a case: it is judged
    /// on its values, which are not recorded.
    unrecorded: bool,
    /// What only warned: each busy calibration under [`BusyPolicy::Warn`].
    warnings: Vec<String>,
    /// Failures the run's report and the workflow's annotations name besides
    /// the case's own failure: a case whose busy calibration left none of its
    /// normalised values judged.
    errors: Vec<String>,
}

/// The 10,000-ballot tally of the run, which the 100,000-ballot one's
/// marginal cost is measured from.
#[derive(Clone, Debug, Default, PartialEq)]
enum Scaling {
    /// No 10,000-ballot case started in this run.
    #[default]
    NotRun,
    /// It started and did not finish.
    Started,
    /// It finished without a tally that can be a reference, and why.
    Unusable(String),
    /// Its tally was not judged because a calibration beside a busy stack
    /// drifted, which [`BusyPolicy::Warn`] only warns of; why.
    Excused(String),
    /// Its judged tally, and whether the case recorded its values (a busy
    /// calibration under [`BusyPolicy::Warn`] did not: neither does the
    /// marginal cost measured from it).
    Done(Tallied, bool),
}

/// The run's benchmark state, shared by its cases.
#[derive(Default)]
struct Session {
    history: Option<Json>,
    first_before: Option<Rates>,
    last_after: Option<Rates>,
    /// The largest drift of any case.
    drift: f64,
    unjudged: bool,
    metrics: Vec<Json>,
    entries: Vec<Json>,
    /// Each case's calibrations.
    cases: Vec<Json>,
    scaling: Scaling,
    /// Whether the run read a recorded history: without one nothing is judged.
    history_read: bool,
    /// Until when (Unix ms) the cases so far read the OOM kills: the next case
    /// answers for those after it, between the cases included.
    oom_read_until: u64,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn product() -> String {
    super::product::product().unwrap_or_default()
}

fn directory() -> PathBuf {
    client::output_dir().join(benchmark::DIRECTORY)
}

/// The calibrations a case's judged normalised values use: a report-only
/// value is never judged, so its calibration's drift fails nothing.
fn calibrations(values: &[(Metric, f64)]) -> Vec<Calibration> {
    let mut used = Vec::new();
    for (metric, _) in values {
        if metric.rule == Rule::ReportOnly {
            continue;
        }
        if let Kind::Normalised(which) = metric.kind {
            if !used.contains(&which) {
                used.push(which);
            }
        }
    }
    used
}

/// The largest drift between `before` and `after` of the calibrations `used`.
fn largest_drift(before: &Rates, after: &Rates, used: &[Calibration]) -> f64 {
    used.iter()
        .map(|which| before.drift(after, *which))
        .map(|drift| if drift.is_nan() { f64::INFINITY } else { drift })
        .fold(0.0, f64::max)
}

fn calibration_name(which: Calibration) -> &'static str {
    match which {
        Calibration::SingleCore => "one core",
        Calibration::MultiCore => "all cores",
    }
}

impl Case {
    /// Starts a case: waits for the stack to go idle and calibrates the runner
    /// before its work.
    pub fn start(profile: Profile, name: &str) -> Self {
        let before = Calibrated::measure();
        if profile == Profile::ScalingTally {
            if let Ok(mut guard) = SESSION.lock() {
                guard.get_or_insert_with(Session::default).scaling = Scaling::Started;
            }
        }
        Self {
            started_ms: now_ms(),
            before,
            ..Self::empty(profile, name)
        }
    }

    fn empty(profile: Profile, name: &str) -> Self {
        Self {
            profile,
            name: name.to_string(),
            started_ms: 0,
            before: Calibrated {
                quiet: Quiet::none(),
                rates: Rates {
                    single: 1.0,
                    multi: 1.0,
                },
                during: None,
                rounds: Vec::new(),
            },
            values: Vec::new(),
            tallied: None,
            excused: Vec::new(),
            unmeasured: Vec::new(),
            required_memory: Vec::new(),
            failures: Vec::new(),
            unrecorded: false,
            warnings: Vec::new(),
            errors: Vec::new(),
        }
    }

    /// A case started without calibrating, for tests.
    #[cfg(test)]
    fn start_at(profile: Profile) -> Self {
        Self::empty(profile, "")
    }

    /// The runner's calibration before the case's work.
    pub fn before(&self) -> &Calibrated {
        &self.before
    }

    /// Records `value` of `metric` when the case's profile measures it, as a
    /// report only when the profile reports it only.
    pub fn record(&mut self, metric: Metric, value: f64) {
        if self.profile.measures(&metric.name) && value.is_finite() {
            let metric = if self.profile.reports_only(&metric.name) {
                metric.report_only()
            } else {
                metric
            };
            self.values.push((metric, value));
        }
    }

    /// Records the tally the case measured, for the tally's marginal cost.
    pub fn tallied(&mut self, seconds: f64, ballots: i64) {
        self.tallied = Some((seconds, ballots));
    }

    /// Says why a required metric is absent in this run by design.
    pub fn excuse(&mut self, metric: &str, reason: String) {
        self.excused.push((metric.to_string(), reason));
    }

    /// Something besides the metrics that fails the case when it ends, and
    /// keeps its values out of the recorded history.
    pub fn fail_with(&mut self, reason: String) {
        self.failures.push(reason);
    }

    /// Ends the case for `shape`: reads the memory samples, waits for the
    /// stack to go idle and calibrates again (once more when the drift is past
    /// the bound), judges every value, writes the run's files and fails on any
    /// regression.
    ///
    /// # Errors
    /// Values worse than their recorded runs allow, required values not
    /// measured, a runner too noisy to judge, OOM kills, a stopped sampler, a
    /// history that is not valid, or the files not being written.
    pub fn finish(mut self, ctx: &mut Ctx<'_>, shape: &str) -> Result<(), Failure> {
        let ended_ms = now_ms();
        self.read_memory(ctx, ended_ms);
        ctx.info(format!(
            "Before the case {}; the runner signed {:.0} Ed25519 signatures per second on one \
             core and {:.0} on all.",
            self.before.quiet.describe(),
            self.before.rates.single,
            self.before.rates.multi
        ));
        let mut after = Calibrated::measure_after(&self.before.quiet);
        ctx.info(format!(
            "After the case {}; the runner signed {:.0} and {:.0}.",
            after.quiet.describe(),
            after.rates.single,
            after.rates.multi
        ));
        let mut guard = SESSION
            .lock()
            .map_err(|_| Failure::fail("The benchmark session is poisoned"))?;
        let session = guard.get_or_insert_with(Session::default);
        if session.history.is_none() {
            let path = std::env::var(HISTORY_VARIABLE)
                .ok()
                .filter(|path| !path.is_empty())
                .map(PathBuf::from);
            session.history_read = path.is_some();
            if path.is_none() {
                ctx.warn(format!(
                    "No history: nothing judged. {HISTORY_VARIABLE} names no recorded runs (on CI the \
                     benchmarks' cache expired or was evicted, or no push recorded one yet), so \
                     every value is no-baseline."
                ));
            }
            let mut history = benchmark::read_history(path.as_deref()).map_err(|error| {
                Failure::fail(format!(
                    "{error:#}. Nothing is judged against it; replace it deliberately (see \
                     \"Benchmarks\" in the battery's run guide)."
                ))
            })?;
            let accepted = accepted_keys();
            if !accepted.is_empty() {
                let before = match std::env::var(ACCEPT_BEFORE_VARIABLE) {
                    Ok(at) if !at.trim().is_empty() => Some(
                        chrono::DateTime::parse_from_rfc3339(at.trim()).map_err(|error| {
                            Failure::fail(format!(
                                "{ACCEPT_BEFORE_VARIABLE}={at} is not an RFC 3339 time \
                                 ({error}): the accepted keys' values to drop are unknown."
                            ))
                        })?,
                    ),
                    _ => None,
                };
                let (kept, dropped) = benchmark::without_keys(&history, &accepted, before);
                let when = before.map_or(String::new(), |before| {
                    format!(" (those recorded before the accepting run, created {before})")
                });
                ctx.warn(format!(
                    "Accepting a new level of {} ({ACCEPT_VARIABLE}): {dropped} recorded value(s) \
                     of them dropped{when}, so they are judged against the values recorded \
                     since, no-baseline until three are, and this run records its value; every \
                     other key is judged as usual.",
                    accepted.join(", ")
                ));
                history = kept;
            }
            session.history = Some(history);
        }
        let history = session
            .history
            .clone()
            .unwrap_or_else(benchmark::empty_history);
        // The rates on the cores the stack left free: a load the stack keeps up through
        // the case lowers neither the history's scale nor the case's drift.
        let before = self.before.free();
        // The marginal cost is a one-core time: it joins the values first.
        let mut used = calibrations(&self.values);
        if self.profile == Profile::FullTally && !used.contains(&Calibration::SingleCore) {
            used.insert(0, Calibration::SingleCore);
        }
        let mut remeasured = false;
        let mut first_after = None;
        if largest_drift(&before, &after.free(), &used) > benchmark::MAX_DRIFT {
            ctx.warn(format!(
                "The runner's calibration moved by {:.1}% during the case, more than the {:.0}% \
                 a normalised value can be judged with: calibrating once more.",
                largest_drift(&before, &after.free(), &used) * 100.0,
                benchmark::MAX_DRIFT * 100.0
            ));
            first_after = Some(after);
            after = Calibrated::measure_after(&self.before.quiet);
            remeasured = true;
            ctx.info(format!(
                "Calibrated again: {}; the runner signed {:.0} and {:.0}.",
                after.quiet.describe(),
                after.rates.single,
                after.rates.multi
            ));
        }
        // Every calibration must have found the stack idle.
        let require_samples = require_tools();
        let mut waits = vec![(&self.before, "before the case's work")];
        if let Some(first) = &first_after {
            waits.push((first, "after the case's work"));
            waits.push((&after, "when calibrated again after the case's work"));
        } else {
            waits.push((&after, "after the case's work"));
        }
        self.failures
            .extend(unsampled_reasons(&waits, require_samples));
        for (calibrated, when) in [waits.first(), waits.last()].into_iter().flatten() {
            for note in calibrated.round_notes(when) {
                ctx.warn(note.clone());
                self.warnings.push(note);
            }
            if calibrated.spreads_a_gap() && !self.unrecorded {
                let note = format!(
                    "The all-core calibration {when} spread a gap in the sampler's rounds: the \
                     case is judged, and nothing of it is recorded."
                );
                ctx.warn(note.clone());
                self.warnings.push(note);
                self.unrecorded = true;
            }
        }
        let busy = busy_reasons(&waits);
        // Under BusyPolicy::Warn a calibration beside a busy stack only warns, and so does
        // the drift of the all-core rate a stack busy before the work alone causes
        // ([`Busy::excuses`]).
        let warned_busy = BusyPolicy::from_env() == BusyPolicy::Warn && !busy.reasons.is_empty();
        match BusyPolicy::from_env() {
            BusyPolicy::Warn if !busy.reasons.is_empty() => {
                // A pull request's runner: the busy calibration is said, the case is judged
                // on its values as measured, and nothing of it is recorded.
                for reason in &busy.reasons {
                    ctx.warn(format!(
                        "{reason} ({BUSY_VARIABLE}={}: a warning here, a failure on a push.)",
                        BusyPolicy::Warn.as_str()
                    ));
                }
                self.warnings.extend(busy.reasons.iter().cloned());
                self.unrecorded = true;
            }
            _ => self.failures.extend(busy.reasons.iter().cloned()),
        }
        // The next case answers for the kills after what this one judged.
        session.oom_read_until = self.read_oom_between(session.oom_read_until, ended_ms);
        let after_free = after.free();
        let drift_of = |which: Calibration| before.drift(&after_free, which);
        let mean_of = |which: Calibration| (before.of(which) + after_free.of(which)) / 2.0;
        let drifted: Vec<Calibration> = used
            .iter()
            .copied()
            .filter(|which| {
                let drift = drift_of(*which);
                drift.is_nan() || drift > benchmark::MAX_DRIFT
            })
            .collect();
        let noisy: Vec<String> = drifted
            .iter()
            .map(|which| match which {
                Calibration::SingleCore => format!(
                    "{} from {:.0} to {:.0} signatures per second ({:.1}%)",
                    calibration_name(*which),
                    before.of(*which),
                    after_free.of(*which),
                    drift_of(*which) * 100.0
                ),
                Calibration::MultiCore => {
                    let beside = |calibrated: &Calibrated| {
                        let (measured, stack) = calibrated.counted_multi();
                        format!(
                            "{measured:.0} beside {}",
                            stack.map_or("an unknown share of the stack".to_string(), |stack| {
                                format!("{stack:.2} of the stack's cores")
                            })
                        )
                    };
                    format!(
                        "{} from {:.0} to {:.0} signatures per second on the cores the stack \
                         left free (measured {} and {}) ({:.1}%)",
                        calibration_name(*which),
                        before.of(*which),
                        after_free.of(*which),
                        beside(&self.before),
                        beside(&after),
                        drift_of(*which) * 100.0
                    )
                }
            })
            .collect();
        // The marginal cost is one of the case's values before the drift's excuse names them.
        self.add_marginal(ctx, session, mean_of(Calibration::SingleCore));
        let warned_noisy = warned_busy && busy.excuses_drift() && !drifted.is_empty();
        if warned_noisy {
            // The normalised values the drift leaves unjudged, and those it leaves judged.
            let (unjudged, still_judged): (Vec<&Metric>, Vec<&Metric>) = self
                .values
                .iter()
                .map(|(metric, _)| metric)
                .filter(|metric| {
                    metric.rule != Rule::ReportOnly && matches!(metric.kind, Kind::Normalised(_))
                })
                .partition(|metric| match metric.kind {
                    Kind::Normalised(which) => drifted.contains(&which),
                    Kind::Absolute => false,
                });
            let names = |metrics: &[&Metric]| {
                metrics
                    .iter()
                    .map(|metric| metric.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let reason = format!(
                "The calibration beside a stack busy before the work moved by more than the {:.0}% \
                 a normalised value can be judged with ({}): the case's normalised values {} are \
                 unjudged ({BUSY_VARIABLE}={}: a warning here, a failure on a push).",
                benchmark::MAX_DRIFT * 100.0,
                noisy.join("; "),
                if unjudged.is_empty() {
                    "on that rate".to_string()
                } else {
                    names(&unjudged)
                },
                BusyPolicy::Warn.as_str()
            );
            ctx.warn(reason.clone());
            self.warnings.push(reason);
            // Nothing judged never passes: with every normalised value unjudged the excuse
            // would leave the case passing on its absolute values alone.
            if !unjudged.is_empty() && still_judged.is_empty() {
                let error = format!(
                    "Nothing of the case's normalised values was judged: the calibration beside a \
                     stack busy before the work moved too far for {} to be judged, and the case \
                     has no other. A busy calibration only warns ({BUSY_VARIABLE}={}), but a \
                     case judged on nothing fails; run it again on a quieter runner.",
                    names(&unjudged),
                    BusyPolicy::Warn.as_str()
                );
                self.errors.push(error.clone());
                self.failures.push(error);
            }
        } else if !noisy.is_empty() {
            self.failures.push(format!(
                "The runner is too noisy to judge this case: its calibration moved by more than \
                 the {:.0}% a normalised value can be judged with between its calibrations on the \
                 idle stack, and again when calibrated once more ({}). Its normalised values are \
                 unjudged and nothing of the case is recorded; run it again on a quieter runner.",
                benchmark::MAX_DRIFT * 100.0,
                noisy.join("; ")
            ));
        }
        // An all-core value is marked corrected, and compared with marked ones, only when
        // both its calibrations were corrected round by round.
        let corrected = self.before.corrected_per_round() && after.corrected_per_round();
        let drift = largest_drift(&before, &after_free, &used);
        let product = product();
        let commit = std::env::var("GITHUB_SHA").unwrap_or_default();
        let recorded_at = chrono::Utc::now().to_rfc3339();
        let missing = self.missing(&product);
        let mut failed = Vec::new();
        let mut judged = Vec::new();
        for (metric, value) in &self.values {
            let key = benchmark::key(&product, shape, &metric.name);
            let (calibration, drift) = match metric.kind {
                Kind::Normalised(which) => (Some(mean_of(which)), drift_of(which)),
                Kind::Absolute => (None, 0.0),
            };
            // An all-core value is compared only with values calibrated on the cores the
            // stack left free, as its own is.
            let recorded: Vec<Recorded> = if metric.kind == Kind::Normalised(Calibration::MultiCore)
            {
                benchmark::recorded_where(&history, &key, |entry| {
                    (entry[benchmark::STACK_CORRECTED] == benchmark::STACK_CORRECTION) == corrected
                })
            } else {
                benchmark::recorded(&history, &key)
            };
            let judgement = benchmark::judge(metric, *value, calibration, &recorded, drift);
            let entry = benchmark::metric_entry(&key, &self.name, metric, *value, &judgement);
            let line = describe(&entry);
            if judgement.verdict.fails() && judgement.verdict != Verdict::Unjudged {
                failed.push(line);
            } else {
                ctx.info(line);
            }
            session.metrics.push(entry);
            judged.push((
                key,
                metric.name.clone(),
                *value,
                calibration,
                drift,
                judgement.verdict,
                metric.kind == Kind::Normalised(Calibration::MultiCore),
            ));
        }
        for (name, reason) in &missing {
            let key = benchmark::key(&product, shape, name);
            let entry = benchmark::missing_entry(&key, &self.name, &placeholder(name), reason);
            failed.push(format!("{key}: not measured ({reason})"));
            session.metrics.push(entry);
        }
        for (name, reason) in &self.excused {
            ctx.info(format!("{name} is not measured in this run: {reason}."));
        }
        // A case judged whole: no failure besides its metrics (the runner's noise
        // included) and no missing value. It records its values unless a busy calibration
        // only warned; and of those only the ones that passed: a slower or worse value never
        // joins the history, so the baseline never moves towards a regression.
        let whole = self.failures.is_empty() && missing.is_empty();
        let valid = whole && !self.unrecorded;
        if valid {
            for (key, _, value, calibration, drift, verdict, all_cores) in &judged {
                // A report-only value of a calibration that drifted past the
                // bound is shown, not recorded: its calibration is not the runner's.
                if verdict.records() && *drift <= benchmark::MAX_DRIFT {
                    let mut entry = json!({
                        "key": key,
                        "value": value,
                        "calibration": calibration,
                        "drift": benchmark::round_drift(*drift),
                        "commit": commit,
                        "recorded_at": recorded_at,
                    });
                    if *all_cores && corrected {
                        entry[benchmark::STACK_CORRECTED] = json!(benchmark::STACK_CORRECTION);
                    }
                    session.entries.push(entry);
                } else if verdict.fails() && *verdict != Verdict::Unjudged {
                    ctx.warn(format!(
                        "{key} is not recorded: it was judged {}, and only a value that \
                         passed joins the history.",
                        verdict.as_str()
                    ));
                }
            }
        } else {
            ctx.warn(if self.failures.is_empty() && missing.is_empty() {
                "A calibration found the stack busy: none of the case's values are recorded."
            } else {
                "The case failed: none of its values are recorded."
            });
        }
        if self.profile == Profile::ScalingTally {
            let tally_judged = judged.iter().any(|(_, name, _, _, _, verdict, _)| {
                name == metrics::TALLY && *verdict != Verdict::Unjudged
            });
            session.scaling = match self.tallied {
                Some((seconds, ballots)) if whole && tally_judged => Scaling::Done(
                    Tallied {
                        seconds,
                        ballots,
                        calibration: mean_of(Calibration::SingleCore),
                    },
                    valid,
                ),
                Some(_) if !tally_judged && warned_noisy => Scaling::Excused(
                    "the 10,000-ballot case's tally was not judged: a calibration beside a busy \
                     stack moved too far"
                        .into(),
                ),
                Some(_) if !tally_judged => {
                    Scaling::Unusable("its tally was not judged (the runner was too noisy)".into())
                }
                Some(_) => Scaling::Unusable("it failed".into()),
                None => Scaling::Unusable("it measured no tally".into()),
            };
        }
        let unjudged = judged
            .iter()
            .any(|(_, _, _, _, _, verdict, _)| *verdict == Verdict::Unjudged);
        session.drift = session
            .drift
            .max(if drift.is_finite() { drift } else { 0.0 });
        session.unjudged |= unjudged;
        session.first_before.get_or_insert(before);
        session.last_after = Some(after_free);
        // The rates judged with (the all-core one on the cores the stack left free), the
        // all-core rate measured and the stack's cores beside it.
        let rates = |calibrated: &Calibrated| {
            let free = calibrated.free();
            json!({
                "single": free.single,
                "multi": free.multi,
                "multi_measured": calibrated.rates.multi,
                "stack_cores": calibrated.stack().and_then(rounded),
                "rounds": calibrated.rounds.iter().map(|round| json!({
                    "multi_measured": round.rate,
                    "stack_cores": round.stack.and_then(rounded),
                    "sample_gap_ms": round.gap_ms,
                })).collect::<Vec<_>>(),
            })
        };
        let drift_entry = |which: Calibration| {
            used.contains(&which)
                .then(|| benchmark::round_drift(drift_of(which)))
                .flatten()
        };
        session.cases.push(json!({
            "case": self.name,
            "calibration": {"before": rates(&self.before), "after": rates(&after)},
            "drift": {
                "single": drift_entry(Calibration::SingleCore),
                "multi": drift_entry(Calibration::MultiCore),
            },
            "remeasured": remeasured,
            "idle": {"before": self.before.quiet.to_json(), "after": after.quiet.to_json()},
            "warnings": self.warnings,
            "errors": self.errors,
        }));
        // A case calibrated again keeps its first calibration after the work too.
        if let (Some(first), Some(case)) = (first_after, session.cases.last_mut()) {
            case["calibration"]["first_after"] = rates(&first);
            case["idle"]["first_after"] = first.quiet.to_json();
        }
        let run = run_document(session, &product, &commit, &recorded_at);
        let all = benchmark::with_entries(&history, &session.entries);
        write_files(&directory(), &run, &all).map_err(|error| client::named("OSError", error))?;
        drop(guard);
        failed.append(&mut self.failures);
        if failed.is_empty() {
            Ok(())
        } else {
            Err(assertion(failed.join("\n")))
        }
    }

    /// The required metrics the case did not measure and did not excuse, with why.
    fn missing(&self, product: &str) -> Vec<(String, String)> {
        let measured = |name: &str| self.values.iter().any(|(metric, _)| metric.name == name);
        let excused = |name: &str| self.excused.iter().any(|(known, _)| known == name);
        self.profile
            .required(product)
            .into_iter()
            .map(str::to_string)
            .chain(self.required_memory.iter().cloned())
            .filter(|name| !measured(name) && !excused(name))
            .map(|name| {
                let reason = if let Some((_, reason)) =
                    self.unmeasured.iter().find(|(known, _)| *known == name)
                {
                    reason.clone()
                } else if name.ends_with("_bytes_per_ballot") {
                    "the stack names no database for this store (the overlay's STEP_ROBOT_<STORE>_PG_URL)".to_string()
                } else if name.starts_with(benchmark::MEMORY_PREFIX) {
                    "no memory sample of this limited service in the case's window".to_string()
                } else {
                    "the case did not measure it".to_string()
                };
                (name, reason)
            })
            .collect()
    }

    /// The 100,000-ballot tally adds its marginal cost per ballot over the
    /// run's 10,000-ballot one. Without one the cost is excused when no
    /// 10,000-ballot case ran (a narrowed selection, said as a warning) and
    /// missing, failing the case, when one ran and did not give a tally that
    /// can be a reference.
    fn add_marginal(&mut self, ctx: &mut Ctx<'_>, session: &Session, calibration: f64) {
        if self.profile != Profile::FullTally {
            return;
        }
        let Some((seconds, ballots)) = self.tallied else {
            return;
        };
        let tallied = Tallied {
            seconds,
            ballots,
            calibration,
        };
        let unusable = |reason: String| (metrics::TALLY_MARGINAL.to_string(), reason);
        match &session.scaling {
            Scaling::Done(smaller, recorded) => match marginal(smaller, &tallied) {
                Some((value, slack)) => {
                    if !recorded {
                        ctx.warn(
                            "The 10,000-ballot case was not recorded (a busy stack or a sampler \
                             gap beside a calibration): the marginal cost measured from it is \
                             judged, and nothing of this case is recorded.",
                        );
                        self.unrecorded = true;
                    }
                    self.record(
                        Metric::capped_difference(
                            metrics::TALLY_MARGINAL,
                            Unit::Milliseconds,
                            slack,
                        ),
                        value,
                    );
                }
                None => self.unmeasured.push(unusable(
                    "the 10,000-ballot case did not tally fewer ballots than this one".into(),
                )),
            },
            Scaling::NotRun => {
                let reason = "no 10,000-ballot case ran before it in this run, so the tally's \
                              marginal cost is not measured";
                ctx.warn(format!(
                    "{reason}: run the plurality lane's cases together to judge it."
                ));
                self.excuse(metrics::TALLY_MARGINAL, reason.into());
            }
            Scaling::Started => self.unmeasured.push(unusable(
                "the 10,000-ballot case of this run did not finish".into(),
            )),
            Scaling::Excused(why) => {
                ctx.warn(format!(
                    "{why}: the tally's marginal cost is not measured, and nothing of this case \
                     is recorded ({BUSY_VARIABLE}={}: a warning here, a failure on a push).",
                    BusyPolicy::Warn.as_str()
                ));
                self.excuse(metrics::TALLY_MARGINAL, why.clone());
                self.unrecorded = true;
            }
            Scaling::Unusable(why) => self.unmeasured.push(unusable(format!(
                "the 10,000-ballot case of this run gave no reference tally: {why}"
            ))),
        }
    }

    /// Fails the case on OOM kills outside its window that no case read: from
    /// `from_ms` (the end of the previous case's calibrations, or the lane's
    /// start) to the case's start, which covers the wait between the cases and
    /// this case's calibration before its work, and from `ended_ms` (the end
    /// of its work) to now, after its own calibrations.
    /// Fails the case on the OOM kills between `from_ms` and its work, and
    /// after its work (from `ended_ms`) until now; returns that now, the end
    /// of what it judged.
    fn read_oom_between(&mut self, from_ms: u64, ended_ms: u64) -> u64 {
        let path = directory().join(benchmark::MEMORY_FILE);
        let now = now_ms();
        let samples = samples_past(&path, now);
        if benchmark::sampled_services(&samples).is_empty() {
            return now;
        }
        for (start, end, when) in [
            (
                from_ms,
                self.started_ms,
                "before the case's work (since the previous case's calibrations, or the lane's \
                 start, through this case's calibration)",
            ),
            (
                ended_ms.saturating_add(1),
                now,
                "after the case's work, while its stack went idle and it calibrated",
            ),
        ] {
            if start >= end {
                continue;
            }
            for (service, kills) in benchmark::oom_kills(&samples, start, end) {
                self.failures.push(format!(
                    "The kernel killed {kills} process(es) of {service} for lack of memory {when}"
                ));
            }
        }
        now
    }

    /// Reads the samples of the case's window: fails the case on any OOM
    /// kill, when nothing was sampled, or when the sampler stopped before the
    /// case's end (a partial window is not judged). The full tally also adds
    /// each sampled service's peak memory and requires one of every limited
    /// service the sampler watches.
    fn read_memory(&mut self, ctx: &mut Ctx<'_>, ended_ms: u64) {
        let path = directory().join(benchmark::MEMORY_FILE);
        let samples = samples_past(&path, ended_ms);
        let services = benchmark::sampled_services(&samples);
        let unsampled = benchmark::unsampled_services(&samples);
        if !unsampled.is_empty() {
            self.failures.push(format!(
                "The run script found no running container of {} when the memory sampler \
                 started: its memory and OOM kills are unknown, so the case cannot be judged.",
                unsampled.join(", ")
            ));
        }
        if services.is_empty() {
            self.failures.push(format!(
                "No memory sampler watched this case ({} names no service): its OOM kills (and \
                 the full tally's memory) cannot be judged. The run script samples them while \
                 the plurality lane runs.",
                path.display()
            ));
            return;
        }
        let spacing = benchmark::sample_spacing(&samples);
        let lag = sampler_lag_ms(&samples);
        let last = benchmark::last_sample_ms(&samples).unwrap_or(0);
        if last.saturating_add(lag) < ended_ms {
            self.failures.push(format!(
                "The memory sampler stopped {:.1} s before the case ended (its last sample is \
                 older than {SAMPLER_LAG_INTERVALS} of its rounds, {spacing:.1} s apart): the \
                 case's memory and OOM kills after it are unknown, so its window is not judged.",
                ended_ms.saturating_sub(last) as f64 / 1000.0
            ));
            return;
        }
        let peaks = benchmark::memory_peaks(&samples, self.started_ms, ended_ms);
        for (service, peak) in &peaks {
            if peak.oom_kills > 0 {
                self.failures.push(format!(
                    "The kernel killed {} process(es) of {service} for lack of memory during the case",
                    peak.oom_kills
                ));
            }
        }
        if self.profile == Profile::FullTally {
            self.required_memory = services
                .iter()
                .filter(|(_, limit)| **limit > 0)
                .map(|(service, _)| benchmark::memory_metric(service))
                .collect();
            for (service, peak) in peaks {
                let limit = peak.limit.map(|bytes| bytes as f64 / MIB);
                let footprint = if ELASTIC.contains(&service.as_str()) {
                    Footprint::Elastic
                } else {
                    Footprint::Process
                };
                self.values.push((
                    Metric::memory(&service, limit, footprint),
                    peak.peak as f64 / MIB,
                ));
            }
        }
        ctx.info(format!(
            "The memory sampler watched {} service(s) during the case.",
            services.len()
        ));
    }
}

/// The samples at `path` once the sampler wrote one at or after `until_ms`,
/// or once it had the time to ([`MEMORY_SAMPLE_WAIT`], or longer when its
/// rounds are further apart).
fn samples_past(path: &Path, until_ms: u64) -> String {
    let waited = Instant::now();
    loop {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let last = benchmark::last_sample_ms(&text).unwrap_or(0);
        let lag = sampler_lag_ms(&text);
        let wait = MEMORY_SAMPLE_WAIT.max(Duration::from_millis(lag));
        // A sampler already further behind than its rounds allow stopped.
        let stopped = last.saturating_add(lag) < until_ms.min(now_ms());
        // The sampler writes a round's services one by one: the first round past `until_ms`
        // is whole once the next one began. Read while it was half written, the services
        // not yet written had no sample past the end, and the calibration's last all-core
        // round lost its level (both tallies' calibrations after the work in a release 10.1
        // lane of review round 12).
        let whole = benchmark::rounds_from(&text, until_ms) >= 2;
        if whole || stopped || waited.elapsed() >= wait {
            break text;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// One line of a judged metric.
fn describe(entry: &Json) -> String {
    let unit = entry["unit"].as_str().unwrap_or_default();
    let allowed = match entry["allowed"].as_f64() {
        Some(allowed) => format!(", allowed {allowed:.3} {unit}"),
        None => String::new(),
    };
    format!(
        "{}: {:.3} {unit}{allowed} ({}; recorded {})",
        entry["key"].as_str().unwrap_or_default(),
        entry["value"].as_f64().unwrap_or_default(),
        entry["verdict"].as_str().unwrap_or_default(),
        entry["recorded"]
    )
}

fn run_document(session: &Session, product: &str, commit: &str, recorded_at: &str) -> Json {
    let rate = |rates: Option<Rates>, single: bool| {
        rates.map(|rates| if single { rates.single } else { rates.multi })
    };
    json!({
        "version": benchmark::VERSION,
        "product": product,
        "commit": commit,
        "recorded_at": recorded_at,
        "runner": benchmark::runner(),
        "calibration": {
            "before": rate(session.first_before, true),
            "after": rate(session.last_after, true),
            "multi_before": rate(session.first_before, false),
            "multi_after": rate(session.last_after, false),
        },
        "drift": benchmark::round_drift(session.drift),
        "unjudged": session.unjudged,
        "history": session.history_read,
        "cases": session.cases,
        "metrics": session.metrics,
    })
}

fn write_files(directory: &Path, run: &Json, history: &Json) -> std::io::Result<()> {
    std::fs::create_dir_all(directory)?;
    let pretty = |value: &Json| serde_json::to_string_pretty(value).unwrap_or_default();
    std::fs::write(directory.join(benchmark::RUN_FILE), pretty(run))?;
    std::fs::write(directory.join(benchmark::HISTORY_FILE), pretty(history))?;
    std::fs::write(
        directory.join(benchmark::SUMMARY_FILE),
        benchmark::summary(run),
    )
}

/// The tally's phases, from the executions the tally session appended.
///
/// OVCS's executions carry `status.boards`, each board's phase
/// (`BALLOTS_PENDING`, `BALLOTS_POSTED`, `MIXING`, `DECRYPTING`, `DECRYPTED`);
/// release 10.1's carry `status.elections_status`, each election's
/// (`WAITING`, `MIXING`, `DECRYPTING`, `SUCCESS`). An execution's `created_at`
/// is when the platform saw that state. Mixing runs from the first execution
/// in which any board or election mixes to the first in which every one has
/// mixed (decrypts or has decrypted); decryption from there to the first in
/// which every one has decrypted; results from there to the execution that
/// names the results. A phase that begins and ends in the same execution
/// passed between two of them, and is not seen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Phases {
    pub mixing: Option<f64>,
    pub decryption: Option<f64>,
    pub results: Option<f64>,
}

/// How far a board or an election is: 0 waiting, 1 mixing, 2 decrypting, 3 decrypted.
fn progress(phase: &str) -> u8 {
    match phase {
        "MIXING" => 1,
        "DECRYPTING" => 2,
        "DECRYPTED" | "SUCCESS" => 3,
        _ => 0,
    }
}

/// The phases of `executions` (`[{created_at, status, results_event_id}]`, any order).
pub fn phases(executions: &[Json]) -> Phases {
    let mut timeline: Vec<(f64, Vec<u8>, bool)> = executions
        .iter()
        .filter_map(|execution| {
            let at = chrono::DateTime::parse_from_rfc3339(execution["created_at"].as_str()?)
                .ok()?
                .timestamp_micros() as f64
                / 1e6;
            let status = &execution["status"];
            let units = status["boards"]
                .as_array()
                .filter(|boards| !boards.is_empty())
                .map(|boards| {
                    boards
                        .iter()
                        .map(|board| progress(board["phase"].as_str().unwrap_or_default()))
                        .collect()
                })
                .or_else(|| {
                    status["elections_status"].as_array().map(|elections| {
                        elections
                            .iter()
                            .map(|election| {
                                progress(election["status"].as_str().unwrap_or_default())
                            })
                            .collect()
                    })
                })
                .unwrap_or_default();
            Some((at, units, !execution["results_event_id"].is_null()))
        })
        .collect();
    timeline.sort_by(|a, b| a.0.total_cmp(&b.0));
    let first = |test: &dyn Fn(&[u8], bool) -> bool| {
        timeline
            .iter()
            .find(|(_, units, results)| test(units, *results))
            .map(|(at, _, _)| *at)
    };
    let mixing_started = first(&|units, _| units.iter().any(|unit| *unit >= 1));
    let mixed = first(&|units, _| !units.is_empty() && units.iter().all(|unit| *unit >= 2));
    let decrypted = first(&|units, _| !units.is_empty() && units.iter().all(|unit| *unit >= 3));
    let results = first(&|_, results| results);
    let span = |from: Option<f64>, to: Option<f64>| match (from, to) {
        (Some(from), Some(to)) if to > from => Some(to - from),
        _ => None,
    };
    Phases {
        mixing: span(mixing_started, mixed),
        decryption: span(mixed, decrypted),
        results: span(decrypted, results),
    }
}

/// Per-ballot metrics of the phases, in ms per ballot.
pub fn phase_metrics(phases: &Phases, ballots: i64) -> Vec<(Metric, f64)> {
    if ballots <= 0 {
        return Vec::new();
    }
    let per_ballot = |seconds: f64| seconds * 1000.0 / ballots as f64;
    let tick = per_ballot(TICK_SECONDS);
    [
        (metrics::MIXING, phases.mixing),
        (metrics::DECRYPTION, phases.decryption),
        (metrics::RESULTS, phases.results),
    ]
    .into_iter()
    .filter_map(|(name, seconds)| {
        Some((
            Metric::capped_time(name, Unit::Milliseconds, tick),
            per_ballot(seconds?),
        ))
    })
    .collect()
}

/// The metrics of a cast load: none when no cast completed in the window,
/// which measured nothing (the case fails on it).
pub fn load_metrics(outcome: &super::cast_load::Outcome) -> Vec<(Metric, f64)> {
    let multi = Kind::Normalised(benchmark::Calibration::MultiCore);
    let latency = |name: &str| {
        Metric::new(
            name,
            Unit::Milliseconds,
            Direction::Lower,
            multi,
            benchmark::LOAD_RULE,
        )
    };
    if outcome.counted == 0 {
        return Vec::new();
    }
    let mut found = vec![(
        Metric::new(
            metrics::CASTS_PER_SECOND,
            Unit::BallotsPerSecond,
            Direction::Higher,
            multi,
            benchmark::LOAD_RULE,
        ),
        outcome.casts_per_second,
    )];
    for (name, value) in [
        (metrics::CAST_P50, outcome.cast_p50_ms),
        (metrics::CAST_P99, outcome.cast_p99_ms),
        (metrics::LOGIN_P50, outcome.login_p50_ms),
    ] {
        if let Some(value) = value {
            found.push((latency(name), value));
        }
    }
    found
}

/// The shape of a case: electorate and areas, and for a load its concurrency and window.
pub fn shape(electorate: i64, areas: usize, load: Option<&super::cast_load::Plan>) -> String {
    shape_of(
        electorate,
        areas,
        load.map(|plan| (plan.concurrency as u64, plan.measured.as_secs())),
    )
}

/// [`shape`] from its numbers: the electorate, the areas, and a load's voters
/// at a time and measured seconds.
pub fn shape_of(
    electorate: impl std::fmt::Display,
    areas: impl std::fmt::Display,
    load: Option<(u64, u64)>,
) -> String {
    match load {
        None => format!("{electorate}x{areas}"),
        Some((voters, seconds)) => format!("{electorate}x{areas}-{voters}voters-{seconds}s"),
    }
}

/// Bytes per ballot of each store, from sizes before and after the ballots arrived.
pub fn storage_metrics(
    before: &BTreeMap<&'static str, u64>,
    after: &BTreeMap<&'static str, u64>,
    ballots: i64,
) -> Vec<(Metric, f64)> {
    if ballots <= 0 {
        return Vec::new();
    }
    after
        .iter()
        .filter_map(|(name, after)| {
            let before = before.get(name)?;
            let grown = after.saturating_sub(*before) as f64;
            Some((Metric::storage(name), grown / ballots as f64))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::cast_load::Outcome;

    #[test]
    fn profiles_name_what_they_measure() {
        assert_eq!(Profile::parse("full tally").unwrap(), Profile::FullTally);
        assert!(Profile::parse("everything").is_err());
        assert!(Profile::FullTally.measures(metrics::VOTER_IMPORT));
        assert!(Profile::FullTally.measures("bulletin_board_bytes_per_ballot"));
        assert!(Profile::FullTally.measures("peak_memory_windmill"));
        assert!(!Profile::FullTally.measures(metrics::CASTS_PER_SECOND));
        assert!(Profile::CastLoad.measures("electoral_log_bytes_per_ballot"));
        assert!(!Profile::ScalingTally.measures(metrics::VOTER_IMPORT));
    }

    /// Review round 4: a metric the case never measured (a lost
    /// STEP_ROBOT_*_PG_URL) passed silently. Each profile requires its
    /// metrics; the absences by design are the product's.
    #[test]
    fn each_profile_requires_its_metrics_and_names_the_products_absences() {
        let ovcs = Profile::CastLoad.required("ovcs");
        assert!(ovcs.contains(&"ballot_box_bytes_per_ballot"));
        assert!(ovcs.contains(&"electoral_log_bytes_per_ballot"));
        let release = Profile::CastLoad.required("release-10.1");
        assert!(!release.contains(&"electoral_log_bytes_per_ballot"));
        let full = Profile::FullTally.required("ovcs");
        for name in [
            metrics::TALLY,
            metrics::TALLY_MARGINAL,
            metrics::KEY_CEREMONY,
            metrics::RESULTS_DOCUMENTS,
            "bulletin_board_bytes_per_ballot",
        ] {
            assert!(full.contains(&name), "{name}");
        }
        assert!(!Profile::FullTally
            .required("release-10.1")
            .contains(&metrics::RESULTS_DOCUMENTS));
        // The phases are seen only when the executions show them.
        assert!(!full.contains(&metrics::DECRYPTION));
        for profile in [Profile::CastLoad, Profile::ScalingTally, Profile::FullTally] {
            for name in profile.required("ovcs") {
                assert!(profile.measures(name), "{profile:?} {name}");
            }
        }
    }

    #[test]
    fn a_missing_metric_fails_with_its_reason_unless_excused() {
        let mut case = Case {
            required_memory: vec!["peak_memory_windmill".into()],
            ..Case::empty(Profile::ScalingTally, "A case")
        };
        case.record(
            Metric::capped_time(metrics::TALLY, Unit::Seconds, 15.0),
            56.4,
        );
        let missing: Vec<String> = case
            .missing("ovcs")
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(missing, [metrics::TALLY_PER_BALLOT, "peak_memory_windmill"]);
        case.excuse(metrics::TALLY_PER_BALLOT, "not this time".into());
        let missing = case.missing("ovcs");
        assert_eq!(missing.len(), 1);
        assert!(missing[0].1.contains("no memory sample"), "{missing:?}");
        let entry =
            benchmark::missing_entry("k", "A case", &placeholder("peak_memory_windmill"), "x");
        assert_eq!(entry["verdict"], "missing");
        assert_eq!(entry["unit"], "MiB");
        assert!(entry["value"].is_null());
        assert!(Verdict::Missing.fails());
    }

    /// Runs `cases` one after another in one session, each a case of a
    /// profile with its values and the rates of its calibrations (before,
    /// after, and once more when the drift is past the bound), with `samples`
    /// as `benchmarks/memory.tsv` and the history `history`. Gives each case's
    /// message (empty when it passed), `run.json` and `history.json`.
    #[allow(clippy::type_complexity)]
    fn run_cases(
        directory: &Path,
        samples: &str,
        cases: Vec<(Profile, Box<dyn Fn(&mut Case)>, Vec<Rates>, bool)>,
    ) -> (Vec<String>, Json, Json) {
        let benchmarks = directory.join("out").join(benchmark::DIRECTORY);
        std::fs::create_dir_all(&benchmarks).unwrap();
        std::fs::write(benchmarks.join(benchmark::MEMORY_FILE), samples).unwrap();
        let mut messages = Vec::new();
        for (profile, fill, rates, finishes) in cases {
            FAKE_RATES.lock().unwrap().extend(rates);
            let outcome = crate::test_support::run_with_ctx(move |ctx| {
                let mut case = Case::start(profile, &format!("{profile:?}"));
                // The case's window: the 20 s before its end.
                case.started_ms = now_ms().saturating_sub(20_000);
                fill(&mut case);
                if finishes {
                    case.finish(ctx, "shape")
                } else {
                    Ok(())
                }
            });
            assert!(FAKE_RATES.lock().unwrap().is_empty(), "rates left over");
            messages.push(outcome.message);
        }
        let read = |name: &str| -> Json {
            serde_json::from_str(&std::fs::read_to_string(benchmarks.join(name)).unwrap()).unwrap()
        };
        (
            messages,
            read(benchmark::RUN_FILE),
            read(benchmark::HISTORY_FILE),
        )
    }

    fn rates(single: f64, multi: f64) -> Rates {
        Rates { single, multi }
    }

    /// Samples of `windmill` (limit 2.5 GiB) every second from 30 s before
    /// now to `until` seconds after it, idle, with `kills` OOM kills from
    /// `killed_after` seconds after now.
    fn idle_samples(until: i64, kills: u64, killed_after: i64) -> String {
        let now = now_ms() as i64;
        let mut text = String::from("#\tinterval\t1\n#\tservice\twindmill\t2684354560\n");
        for second in -30..=until {
            let at = now + second * 1000;
            let killed = if second >= killed_after { kills } else { 0 };
            text.push_str(&format!(
                "{at}\twindmill\t943718400\t2684354560\t{killed}\t5000000\n"
            ));
        }
        text
    }

    /// [`idle_samples`] with a second container, `graphql-engine`, sampled
    /// for its CPU alone and using `cores` all along, and `unsampled` services
    /// the run script found no container of.
    fn samples_with_engine(cores: f64, unsampled: &[&str]) -> String {
        let now = now_ms() as i64;
        let mut text = idle_samples(60, 0, 0);
        text.push_str("#\tidle\tgraphql-engine\n");
        for service in unsampled {
            text.push_str(&format!("#\tunsampled\t{service}\n"));
        }
        for second in -30..=60i64 {
            let at = now + second * 1000;
            let used = ((second + 30) as f64 * cores * 1e6) as u64;
            text.push_str(&format!("{at}\tgraphql-engine\tcpu\t{used}\n"));
        }
        text
    }

    fn the_10k_tally(case: &mut Case) {
        case.record(
            Metric::capped_time(metrics::TALLY, Unit::Seconds, 15.0),
            56.4,
        );
        case.record(
            Metric::capped_time(metrics::TALLY_PER_BALLOT, Unit::Milliseconds, 1.5),
            5.64,
        );
        case.tallied(56.4, 10_000);
    }

    fn the_load(case: &mut Case) {
        for (metric, value) in load_metrics(&Outcome {
            casts_per_second: 39.5,
            cast_p50_ms: Some(75.0),
            cast_p99_ms: Some(122.0),
            login_p50_ms: Some(96.0),
            counted: 2_400,
            accepted: 2_400,
            failures: Vec::new(),
            exhausted: false,
        }) {
            case.record(metric, value);
        }
        case.record(Metric::storage("ballot_box_bytes_per_ballot"), 2_540.0);
        case.record(Metric::storage("electoral_log_bytes_per_ballot"), 6_302.0);
    }

    fn the_100k_tally(case: &mut Case) {
        let spread = |name: &str| Metric::spread_time(name, Unit::Seconds);
        let capped = |name: &str| Metric::capped_time(name, Unit::Seconds, 15.0);
        case.record(spread(metrics::VOTER_IMPORT), 19.0);
        case.record(spread(metrics::BALLOT_BOX_FILL), 109.0);
        case.record(capped(metrics::KEY_CEREMONY), 25.4);
        case.record(capped(metrics::TALLY), 245.0);
        case.record(capped(metrics::RESULTS_DOCUMENTS), 22.6);
        case.record(
            Metric::capped_time(metrics::TALLY_PER_BALLOT, Unit::Milliseconds, 0.15),
            2.45,
        );
        case.record(Metric::storage("ballot_box_bytes_per_ballot"), 2_159.0);
        case.record(Metric::storage("bulletin_board_bytes_per_ballot"), 769.0);
        case.tallied(245.0, 100_000);
    }

    fn verdicts(run: &Json, case: &str) -> BTreeMap<String, String> {
        run["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|metric| metric["case"] == case)
            .map(|metric| {
                (
                    metric["metric"].as_str().unwrap().to_string(),
                    metric["verdict"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    }

    fn recorded_keys(history: &Json) -> Vec<String> {
        history["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["key"].as_str().unwrap().to_string())
            .collect()
    }

    fn child(test: &str, directory: &Path, history: Option<&Path>) -> bool {
        let out = directory.join("out");
        let history = history.map_or_else(std::ffi::OsString::new, |path| path.into());
        crate::test_support::in_child(
            module_path!(),
            test,
            &[
                ("STEP_E2E_OUTPUT_DIR", out.as_os_str()),
                ("STEP_E2E_PRODUCT", std::ffi::OsStr::new("ovcs")),
                ("STEP_ROBOT_BENCHMARK_HISTORY", history.as_os_str()),
                ("GITHUB_SHA", std::ffi::OsStr::new("abc123")),
                ("STEP_ROBOT_TEST_DIRECTORY", directory.as_os_str()),
                // Unset whatever the suite runs under (CI sets it): a test that needs it
                // says so (ci_requires_the_cpu_samples).
                ("STEP_E2E_REQUIRE_TOOLS", std::ffi::OsStr::new("")),
                (BUSY_VARIABLE, std::ffi::OsStr::new("")),
                (ACCEPT_VARIABLE, std::ffi::OsStr::new("")),
            ],
        )
    }

    /// The directory a [`child`] test works in.
    fn test_directory() -> (Option<tempfile::TempDir>, PathBuf) {
        match std::env::var_os("STEP_ROBOT_TEST_DIRECTORY") {
            Some(directory) if crate::test_support::is_child() => (None, PathBuf::from(directory)),
            _ => {
                let directory = tempfile::tempdir().unwrap();
                let path = directory.path().to_path_buf();
                (Some(directory), path)
            }
        }
    }

    /// Review round 5: a runner whose calibration moved past the bound twice
    /// fails the case on every run, with its report-only values unjudged and
    /// nothing recorded; a case with a missing value records nothing; the
    /// 10,000-ballot tally feeds the marginal cost only once judged.
    #[test]
    fn a_noisy_runner_or_a_missing_value_fails_the_case_and_records_nothing() {
        let (_keep, directory) = test_directory();
        if !child(
            "a_noisy_runner_or_a_missing_value_fails_the_case_and_records_nothing",
            &directory,
            None,
        ) {
            return;
        }
        let steady = vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        // All cores 24% slower after the load, and again once calibrated anew.
        let noisy = vec![
            rates(9_500.0, 92_000.0),
            rates(9_500.0, 70_000.0),
            rates(9_480.0, 69_000.0),
        ];
        // Once more: within the bound the second time.
        let settled = vec![
            rates(9_500.0, 92_000.0),
            rates(9_500.0, 70_000.0),
            rates(9_480.0, 90_000.0),
        ];
        let (messages, run, history) = run_cases(
            &directory,
            &idle_samples(60, 0, 0),
            vec![
                (
                    Profile::ScalingTally,
                    Box::new(the_10k_tally),
                    steady.clone(),
                    true,
                ),
                (Profile::CastLoad, Box::new(the_load), noisy, true),
                (Profile::CastLoad, Box::new(the_load), settled, true),
                (
                    Profile::CastLoad,
                    Box::new(|case: &mut Case| {
                        the_load(case);
                        case.values
                            .retain(|(metric, _)| metric.name != metrics::LOGIN_P50);
                    }),
                    steady.clone(),
                    true,
                ),
            ],
        );
        assert_eq!(messages[0], "", "{messages:?}");
        assert!(
            messages[1].contains("The runner is too noisy to judge this case"),
            "{messages:?}"
        );
        assert!(
            messages[1].contains("all cores from 92000 to 69000"),
            "{messages:?}"
        );
        assert_eq!(messages[2], "", "{messages:?}");
        assert!(
            messages[3].contains("login_p50_ms: not measured"),
            "{messages:?}"
        );
        let noisy = verdicts(&run, "CastLoad");
        // Three load cases share the name; the first's values come first.
        let first: Vec<&Json> = run["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|metric| metric["case"] == "CastLoad")
            .take(5)
            .collect();
        // The judged casts per second and median latency are unjudged; the
        // report-only 99th percentile and sign-in stay report-only (review
        // round 6: never unjudged), and so does the absolute storage.
        let verdicts_of: Vec<(&str, &str)> = first
            .iter()
            .map(|metric| {
                (
                    metric["metric"].as_str().unwrap(),
                    metric["verdict"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            verdicts_of,
            [
                (metrics::CASTS_PER_SECOND, "unjudged"),
                (metrics::CAST_P50, "unjudged"),
                (metrics::CAST_P99, "report-only"),
                (metrics::LOGIN_P50, "report-only"),
                ("ballot_box_bytes_per_ballot", "report-only"),
            ]
        );
        assert!(!noisy.is_empty());
        assert_eq!(run["unjudged"], true);
        let cases = run["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 4);
        assert_eq!(cases[1]["remeasured"], true);
        assert_eq!(cases[1]["calibration"]["first_after"]["multi"], 70_000.0);
        assert_eq!(cases[1]["calibration"]["after"]["multi"], 69_000.0);
        assert_eq!(cases[1]["idle"]["first_after"]["idle"], true);
        assert!(cases[0]["calibration"].get("first_after").is_none());
        assert_eq!(cases[2]["remeasured"], true);
        assert_eq!(cases[0]["remeasured"], false);
        assert_eq!(cases[0]["idle"]["after"]["idle"], true);
        assert_eq!(cases[0]["drift"]["multi"], Json::Null);
        // Only the 10,000-ballot case and the settled load recorded values.
        let keys = recorded_keys(&history);
        assert_eq!(
            keys.iter()
                .filter(|key| key.ends_with("casts_per_second"))
                .count(),
            1,
            "{keys:?}"
        );
        assert!(
            keys.contains(&"ovcs/shape/tally_seconds".to_string()),
            "{keys:?}"
        );
        assert_eq!(keys.len(), 2 + 6, "{keys:?}");
    }

    /// Review round 6: a stack that never went idle was calibrated anyway and
    /// passed, and the idle check read only the seven limited services, so a
    /// busy Hasura read idle. Every container counts; a calibration of a busy
    /// stack fails the case and names the busiest; later waits are short.
    #[test]
    fn a_stack_that_never_goes_idle_fails_the_case() {
        let (_keep, directory) = test_directory();
        if !child(
            "a_stack_that_never_goes_idle_fails_the_case",
            &directory,
            None,
        ) {
            return;
        }
        let steady = || vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        // Hasura spins a core and a half; the limited services are idle.
        let (messages, run, history) = run_cases(
            &directory,
            &samples_with_engine(1.5, &[]),
            vec![(
                Profile::ScalingTally,
                Box::new(the_10k_tally),
                steady(),
                true,
            )],
        );
        assert!(
            messages[0].contains("The stack did not go idle before the case's work"),
            "{messages:?}"
        );
        assert!(
            messages[0].contains("The stack did not go idle after the case's work"),
            "{messages:?}"
        );
        assert!(
            messages[0].contains("busiest: graphql-engine 1.50"),
            "{messages:?}"
        );
        assert!(recorded_keys(&history).is_empty(), "{history}");
        let idle = &run["cases"][0]["idle"]["before"];
        assert_eq!(idle["idle"], false);
        assert_eq!(idle["busiest"][0]["service"], "graphql-engine");
        assert_eq!(idle["threshold"], json!(rounded(idle_threshold(4))));
        // The first wait timed out at its limit; the next one waited less.
        let after = run["cases"][0]["idle"]["after"]["waited_seconds"]
            .as_f64()
            .unwrap();
        assert!(after < 1.0, "{after}");
        // A quiet Hasura: the case passes.
        let (messages, _, _) = run_cases(
            &directory,
            &samples_with_engine(0.1, &[]),
            vec![(
                Profile::ScalingTally,
                Box::new(the_10k_tally),
                steady(),
                true,
            )],
        );
        assert_eq!(messages, [""]);
    }

    /// Review round 6: without CPU samples the stack's idleness was unknown
    /// and nothing failed; CI requires them.
    #[test]
    fn ci_requires_the_cpu_samples() {
        let (_keep, directory) = test_directory();
        if !crate::test_support::in_child(
            module_path!(),
            "ci_requires_the_cpu_samples",
            &[
                ("STEP_E2E_OUTPUT_DIR", directory.join("out").as_os_str()),
                ("STEP_E2E_PRODUCT", std::ffi::OsStr::new("ovcs")),
                ("STEP_ROBOT_BENCHMARK_HISTORY", std::ffi::OsStr::new("")),
                ("STEP_E2E_REQUIRE_TOOLS", std::ffi::OsStr::new("1")),
                ("STEP_ROBOT_TEST_DIRECTORY", directory.as_os_str()),
            ],
        ) {
            return;
        }
        let steady = || vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        // Memory samples without a CPU column.
        let now = now_ms();
        let mut samples = String::from("#\tinterval\t1\n#\tservice\twindmill\t0\n");
        for second in 0..=90u64 {
            let at = now - 30_000 + second * 1000;
            samples.push_str(&format!("{at}\twindmill\t1\t0\t0\t-\n"));
        }
        let (messages, _, _) = run_cases(
            &directory,
            &samples,
            vec![(
                Profile::ScalingTally,
                Box::new(the_10k_tally),
                steady(),
                true,
            )],
        );
        assert!(
            messages[0].contains("No CPU samples said whether the stack was idle before"),
            "{messages:?}"
        );
    }

    /// Review round 6: only the rates of judged values may fail a case on
    /// their drift. The 100,000-ballot case's all-core values are report-only,
    /// so an all-core drift fails nothing and does not take the marginal cost
    /// away; the drifting report-only values are not recorded.
    #[test]
    fn a_report_only_values_drift_fails_nothing() {
        let (_keep, directory) = test_directory();
        if !child("a_report_only_values_drift_fails_nothing", &directory, None) {
            return;
        }
        // All cores 31% faster after the case; one core steady: no second
        // calibration, since no judged value uses all cores.
        let multi_noisy = || vec![rates(9_500.0, 70_000.0), rates(9_480.0, 92_000.0)];
        let (messages, run, history) = run_cases(
            &directory,
            &idle_samples(120, 0, 0),
            vec![
                (
                    Profile::ScalingTally,
                    Box::new(the_10k_tally),
                    vec![rates(9_500.0, 70_000.0), rates(9_480.0, 92_000.0)],
                    true,
                ),
                (
                    Profile::FullTally,
                    Box::new(the_100k_tally),
                    multi_noisy(),
                    true,
                ),
            ],
        );
        assert_eq!(messages, ["", ""], "{messages:?}");
        let full = verdicts(&run, "FullTally");
        assert_eq!(full[metrics::VOTER_IMPORT], "report-only");
        assert_eq!(full[metrics::BALLOT_BOX_FILL], "report-only");
        assert_eq!(full[metrics::TALLY_MARGINAL], "no-baseline");
        assert_eq!(run["unjudged"], false);
        let keys = recorded_keys(&history);
        assert!(
            keys.contains(&"ovcs/shape/tally_seconds".to_string()),
            "{keys:?}"
        );
        assert!(
            !keys.iter().any(|key| key.ends_with(metrics::VOTER_IMPORT)),
            "{keys:?}"
        );
        assert!(
            !keys
                .iter()
                .any(|key| key.ends_with(metrics::BALLOT_BOX_FILL)),
            "{keys:?}"
        );
    }

    /// Review round 6: OOM kills between the cases (while the stack went idle,
    /// or in the next case's calibration) fell in no case's window; a service
    /// down when the sampler started was neither sampled nor required; an
    /// absent history judged nothing without a word.
    #[test]
    fn oom_kills_between_cases_and_unsampled_services_fail_and_no_history_is_said() {
        let (_keep, directory) = test_directory();
        if !child(
            "oom_kills_between_cases_and_unsampled_services_fail_and_no_history_is_said",
            &directory,
            None,
        ) {
            return;
        }
        let steady = || vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        // Killed 25 s before now: before the case's window (its last 20 s).
        let (messages, run, _) = run_cases(
            &directory,
            &idle_samples(60, 1, -25),
            vec![(
                Profile::ScalingTally,
                Box::new(the_10k_tally),
                steady(),
                true,
            )],
        );
        assert!(
            messages[0].contains("The kernel killed 1 process(es) of windmill for lack of memory before the case's work"),
            "{messages:?}"
        );
        assert_eq!(run["history"], false);
        let summary = std::fs::read_to_string(
            directory
                .join("out")
                .join(benchmark::DIRECTORY)
                .join(benchmark::SUMMARY_FILE),
        )
        .unwrap();
        assert!(
            summary.contains("**No history: nothing judged.**"),
            "{summary}"
        );
        // Keycloak was down when the sampler started.
        let (messages, _, _) = run_cases(
            &directory,
            &samples_with_engine(0.0, &["keycloak"]),
            vec![(Profile::CastLoad, Box::new(the_load), steady(), true)],
        );
        assert!(
            messages[0].contains("found no running container of keycloak"),
            "{messages:?}"
        );
    }

    /// Review round 12 (2): the samples past a calibration's end were read as soon as
    /// any sample of a round past it was written, while the sampler was still appending
    /// that round's other services; they had no sample past the end, and the last all-core
    /// round lost its level. The read waits for the round after it to begin.
    #[test]
    fn the_samples_past_an_end_hold_the_whole_round_past_it() {
        let (_keep, directory) = test_directory();
        let path = directory.join("memory.tsv");
        let end = now_ms();
        // A round as the sampler writes it: the limited services first, then the others'
        // CPU alone, every line under the round's time.
        let limited = |at: u64| format!("{at}\twindmill\t1000\t2000\t0\t{}\n", at * 10);
        let cpu = |at: u64, service: &str| format!("{at}\t{service}\tcpu\t{}\n", at * 20);
        let round = |at: u64| format!("{}{}{}", limited(at), cpu(at, "b3"), cpu(at, "beat"));
        let mut text = String::from("#\tinterval\t1\n#\tservice\twindmill\t2000\n");
        text.push_str(&round(end - 1_000));
        // The round past the end, half written.
        text.push_str(&limited(end + 200));
        std::fs::write(&path, &text).unwrap();
        let writer = {
            let path = path.clone();
            std::thread::spawn(move || {
                use std::io::Write;
                std::thread::sleep(Duration::from_millis(1_200));
                let mut file = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&path)
                    .unwrap();
                for service in ["b3", "beat"] {
                    file.write_all(cpu(end + 200, service).as_bytes()).unwrap();
                }
                std::thread::sleep(Duration::from_millis(600));
                file.write_all(limited(end + 1_400).as_bytes()).unwrap();
            })
        };
        let read = samples_past(&path, end);
        writer.join().unwrap();
        assert!(read.contains(&round(end + 200)), "{read}");
        let rounds = [benchmark::Round {
            start_ms: end - 900,
            end_ms: end,
            rate: 92_000.0,
        }];
        assert!(round_levels(&read, &rounds)[0].stack.is_some(), "{read}");
    }

    /// Review round 6: under docker stats the sampler's rounds are seconds
    /// apart, and a working sampler read as stopped.
    #[test]
    fn a_slow_sampler_is_not_a_stopped_one() {
        let (_keep, directory) = test_directory();
        if !child("a_slow_sampler_is_not_a_stopped_one", &directory, None) {
            return;
        }
        let steady = || vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        let now = now_ms();
        let mut samples = String::from("#\tinterval\t1\n#\tservice\twindmill\t0\n");
        // Rounds 9 s apart, the last 8 s ago.
        for round in 0..8u64 {
            let at = now - 8_000 - (7 - round) * 9_000;
            samples.push_str(&format!("{at}\twindmill\t1\t0\t0\n"));
        }
        let (messages, _, _) = run_cases(
            &directory,
            &samples,
            vec![(
                Profile::ScalingTally,
                Box::new(the_10k_tally),
                steady(),
                true,
            )],
        );
        assert!(!messages[0].contains("sampler stopped"), "{messages:?}");
        assert_eq!(messages, [""]);
    }

    /// A case whose stack is idle but for `minio`, which has no numeric CPU
    /// sample, run in the child `test` with `STEP_E2E_REQUIRE_TOOLS=require`:
    /// its message, and what its wait before the work names unknown.
    fn without_a_cpu_sample_of_minio(
        test: &str,
        require: &str,
        policy: &str,
    ) -> Option<(String, Json)> {
        let (_keep, directory) = test_directory();
        if !crate::test_support::in_child(
            module_path!(),
            test,
            &[
                ("STEP_E2E_OUTPUT_DIR", directory.join("out").as_os_str()),
                ("STEP_E2E_PRODUCT", std::ffi::OsStr::new("ovcs")),
                ("STEP_ROBOT_BENCHMARK_HISTORY", std::ffi::OsStr::new("")),
                ("STEP_E2E_REQUIRE_TOOLS", std::ffi::OsStr::new(require)),
                (BUSY_VARIABLE, std::ffi::OsStr::new(policy)),
                ("STEP_ROBOT_TEST_DIRECTORY", directory.as_os_str()),
            ],
        ) {
            return None;
        }
        let steady = || vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        let now = now_ms() as i64;
        let mut samples = samples_with_engine(0.1, &[]);
        samples.push_str("#\tidle\tminio\n");
        for second in -30..=60i64 {
            samples.push_str(&format!("{}\tminio\tcpu\t-\n", now + second * 1000));
        }
        let (mut messages, run, _) = run_cases(
            &directory,
            &samples,
            vec![(
                Profile::ScalingTally,
                Box::new(the_10k_tally),
                steady(),
                true,
            )],
        );
        Some((
            messages.remove(0),
            run["cases"][0]["idle"]["before"]["unknown"].clone(),
        ))
    }

    /// Review round 7: a container with no numeric CPU sample (its cgroup
    /// not resolved, recreated, or started after the sampler) counted as
    /// idle. CI fails on it.
    #[test]
    fn ci_requires_a_cpu_sample_of_every_container() {
        let Some((message, unknown)) =
            without_a_cpu_sample_of_minio("ci_requires_a_cpu_sample_of_every_container", "1", "")
        else {
            return;
        };
        assert_eq!(unknown, json!(["minio"]));
        assert!(
            message.contains("No CPU sample of minio said whether it was idle before"),
            "{message}"
        );
    }

    /// Outside CI the wait names the container and the case passes.
    #[test]
    fn outside_ci_a_missing_cpu_sample_is_named() {
        let Some((message, unknown)) =
            without_a_cpu_sample_of_minio("outside_ci_a_missing_cpu_sample_is_named", "", "")
        else {
            return;
        };
        assert_eq!(unknown, json!(["minio"]));
        assert_eq!(message, "");
    }

    /// Review round 7: one timed-out wait shortened every later one, so the
    /// cases after a busy spell failed with it. A wait that finds the stack
    /// idle gives the next ones their full time again.
    #[test]
    fn a_wait_that_goes_idle_restores_the_full_wait() {
        let (_keep, directory) = test_directory();
        if !child(
            "a_wait_that_goes_idle_restores_the_full_wait",
            &directory,
            None,
        ) {
            return;
        }
        let steady = || vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        let case = || {
            vec![(
                Profile::ScalingTally,
                Box::new(the_10k_tally) as Box<dyn Fn(&mut Case)>,
                steady(),
                true,
            )]
        };
        let waited = |run: &Json, which: &str| {
            run["cases"].as_array().unwrap().last().unwrap()["idle"][which]["waited_seconds"]
                .as_f64()
                .unwrap()
        };
        // Busy: the first wait takes its full second, the next half of it.
        let (_, run, _) = run_cases(&directory, &samples_with_engine(1.5, &[]), case());
        assert!(waited(&run, "before") >= 0.9, "{run}");
        assert!(waited(&run, "after") < 0.9, "{run}");
        // Idle again: its waits end at once.
        let (messages, _, _) = run_cases(&directory, &samples_with_engine(0.1, &[]), case());
        assert_eq!(messages, [""]);
        // Busy once more: the first wait has its full second again.
        let (_, run, _) = run_cases(&directory, &samples_with_engine(1.5, &[]), case());
        assert!(waited(&run, "before") >= 0.9, "{run}");
    }

    /// Review round 7: a sampler whose rounds were 5 s or more apart never
    /// had two samples in the 5 s window, so its stack never read idle. The
    /// window spans four of its rounds.
    #[test]
    fn a_sparse_sampler_still_says_the_stack_is_idle() {
        let (_keep, directory) = test_directory();
        if !child(
            "a_sparse_sampler_still_says_the_stack_is_idle",
            &directory,
            None,
        ) {
            return;
        }
        let steady = || vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        let now = now_ms() as i64;
        let mut samples = String::from("#\tinterval\t5\n#\tservice\twindmill\t0\n");
        for round in -12..=12i64 {
            let at = now + round * 5_000;
            let cpu = 5_000_000 + (round + 12) * 50_000;
            samples.push_str(&format!("{at}\twindmill\t1\t0\t0\t{cpu}\n"));
        }
        assert_eq!(idle_window(&samples), 20_000);
        let (messages, run, _) = run_cases(
            &directory,
            &samples,
            vec![(
                Profile::ScalingTally,
                Box::new(the_10k_tally),
                steady(),
                true,
            )],
        );
        assert_eq!(messages, [""], "{run}");
        assert_eq!(run["cases"][0]["idle"]["before"]["idle"], true);
    }

    /// Review round 7: a case judged the OOM kills up to one time and the
    /// next case read from a later one, so a kill sampled between the two
    /// fell in no window. The next case reads from where the last judged.
    #[test]
    fn the_next_case_reads_the_oom_kills_from_where_the_last_one_judged() {
        let (_keep, directory) = test_directory();
        if !child(
            "the_next_case_reads_the_oom_kills_from_where_the_last_one_judged",
            &directory,
            None,
        ) {
            return;
        }
        let benchmarks = directory.join("out").join(benchmark::DIRECTORY);
        std::fs::create_dir_all(&benchmarks).unwrap();
        let file = benchmarks.join(benchmark::MEMORY_FILE);
        std::fs::write(&file, idle_samples(60, 0, 0)).unwrap();
        let mut first = Case::empty(Profile::ScalingTally, "first");
        let ended = now_ms();
        let judged = first.read_oom_between(0, ended);
        assert!(first.failures.is_empty(), "{:?}", first.failures);
        // A kill sampled just after what the first case judged.
        let samples = std::fs::read_to_string(&file).unwrap();
        let at = judged + 1;
        std::fs::write(
            &file,
            format!("{samples}{at}\twindmill\t943718400\t2684354560\t1\t5000000\n"),
        )
        .unwrap();
        let mut next = Case::empty(Profile::ScalingTally, "next");
        next.started_ms = judged + 2_000;
        next.read_oom_between(judged, now_ms());
        assert!(
            next.failures
                .iter()
                .any(|failure| failure.contains("killed 1 process(es) of windmill")),
            "{:?}",
            next.failures
        );
    }

    /// Review round 8: under STEP_ROBOT_BENCHMARK_BUSY=warn a busy 10,000-ballot case gave
    /// no reference tally, so the 100,000-ballot case failed on its missing marginal cost: a
    /// pull request failed on its runner's neighbour after all. The marginal cost is
    /// measured and judged, and nothing of either case is recorded.
    #[test]
    fn warn_mode_judges_the_marginal_cost_from_a_busy_scaling_tally() {
        let (_keep, directory) = test_directory();
        if !crate::test_support::in_child(
            module_path!(),
            "warn_mode_judges_the_marginal_cost_from_a_busy_scaling_tally",
            &[
                ("STEP_E2E_OUTPUT_DIR", directory.join("out").as_os_str()),
                ("STEP_E2E_PRODUCT", std::ffi::OsStr::new("ovcs")),
                ("STEP_ROBOT_BENCHMARK_HISTORY", std::ffi::OsStr::new("")),
                ("STEP_E2E_REQUIRE_TOOLS", std::ffi::OsStr::new("")),
                (BUSY_VARIABLE, std::ffi::OsStr::new("warn")),
                ("STEP_ROBOT_TEST_DIRECTORY", directory.as_os_str()),
            ],
        ) {
            return;
        }
        let steady = || vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        let (messages, run, history) = run_cases(
            &directory,
            &samples_with_engine(1.5, &[]),
            vec![
                (
                    Profile::ScalingTally,
                    Box::new(the_10k_tally),
                    steady(),
                    true,
                ),
                (Profile::FullTally, Box::new(the_100k_tally), steady(), true),
            ],
        );
        assert_eq!(messages, ["", ""], "{messages:?}");
        let full = verdicts(&run, "FullTally");
        assert_eq!(
            full.get(metrics::TALLY_MARGINAL).map(String::as_str),
            Some("no-baseline"),
            "{full:?}"
        );
        assert!(recorded_keys(&history).is_empty(), "{history}");
        let warnings = run["cases"][0]["warnings"].as_array().unwrap();
        assert!(
            warnings[0]
                .as_str()
                .unwrap()
                .contains("The stack did not go idle before the case's work"),
            "{warnings:?}"
        );
        let summary = benchmark::summary(&run);
        assert!(summary.contains("**Warned, not failed"), "{summary}");
    }

    /// Review round 8: warn mode downgraded every reason a calibration gave, so a missing
    /// CPU sample passed a pull request under STEP_E2E_REQUIRE_TOOLS=1. Only the busy
    /// verdict and the rise in the idle level warn.
    #[test]
    fn warn_mode_still_fails_on_a_missing_cpu_sample() {
        let Some((message, _)) = without_a_cpu_sample_of_minio(
            "warn_mode_still_fails_on_a_missing_cpu_sample",
            "1",
            "warn",
        ) else {
            return;
        };
        assert!(
            message.contains("No CPU sample of minio said whether it was idle before"),
            "{message}"
        );
    }

    /// One push of [`a_slower_value_stays_red_on_every_push_until_the_history_is_reset`]:
    /// a 10,000-ballot tally of `seconds` at `commit`, judged against the history at
    /// `history` (which the push's recorded history then replaces, as CI's cache does).
    fn push(directory: &Path, history: &Path, commit: &str, seconds: f64) -> (String, Json) {
        std::env::set_var("GITHUB_SHA", commit);
        *SESSION.lock().unwrap() = None;
        let (mut messages, run, recorded) = run_cases(
            directory,
            &idle_samples(60, 0, 0),
            vec![(
                Profile::ScalingTally,
                Box::new(move |case: &mut Case| {
                    case.record(
                        Metric::capped_time(metrics::TALLY, Unit::Seconds, 15.0),
                        seconds,
                    );
                    case.record(
                        Metric::capped_time(metrics::TALLY_PER_BALLOT, Unit::Milliseconds, 1.5),
                        seconds / 10.0,
                    );
                    case.tallied(seconds, 10_000);
                }),
                vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)],
                true,
            )],
        );
        std::fs::write(history, recorded.to_string()).unwrap();
        (messages.remove(0), run)
    }

    /// Review round 8: a push whose tally was judged slower still recorded it, so a few
    /// pushes later the slow tally was the baseline and the regression was green. Only a
    /// value that passed joins the history: a 40% slower tally fails on every later push
    /// until the history is reset deliberately.
    #[test]
    fn a_slower_value_stays_red_on_every_push_until_the_history_is_reset() {
        let (_keep, directory) = test_directory();
        let history = directory.join("history.json");
        if !child(
            "a_slower_value_stays_red_on_every_push_until_the_history_is_reset",
            &directory,
            Some(&history),
        ) {
            return;
        }
        let tally = |run: &Json| verdicts(run, "ScalingTally")[metrics::TALLY].clone();
        std::fs::write(&history, benchmark::empty_history().to_string()).unwrap();
        for push_number in 1..=3 {
            let (message, run) = push(&directory, &history, &format!("good{push_number}"), 60.0);
            assert_eq!(message, "", "{message}");
            assert_eq!(tally(&run), "no-baseline");
        }
        // The regression lands, and nothing that comes after it fixes it.
        for push_number in 4..=10 {
            let (message, run) = push(&directory, &history, &format!("slow{push_number}"), 84.0);
            assert_eq!(tally(&run), "slower", "push {push_number}");
            assert!(
                message.contains("tally_seconds"),
                "push {push_number}: {message}"
            );
        }
        let written: Json =
            serde_json::from_str(&std::fs::read_to_string(&history).unwrap()).unwrap();
        let tallies: Vec<f64> =
            benchmark::recorded(&written, &benchmark::key("ovcs", "shape", metrics::TALLY))
                .iter()
                .map(|recorded| recorded.value)
                .collect();
        assert_eq!(tallies, [60.0, 60.0, 60.0]);
        // A deliberate reset (the workflow's dispatch) accepts the slower tally.
        std::fs::write(&history, benchmark::empty_history().to_string()).unwrap();
        let (message, run) = push(&directory, &history, "reset", 84.0);
        assert_eq!(message, "", "{message}");
        assert_eq!(tally(&run), "no-baseline");
    }

    /// Review round 9 (D): a deliberate change of one metric's level kept every push red
    /// until a reset of the whole history, which left every metric unjudged for three
    /// pushes. The keys STEP_ROBOT_BENCHMARK_ACCEPT names lose their recorded runs alone:
    /// they record a first value, and every other key is judged as before.
    #[test]
    fn accepting_keys_drops_their_recorded_runs_alone() {
        let (_keep, directory) = test_directory();
        let history = directory.join("history.json");
        if !child(
            "accepting_keys_drops_their_recorded_runs_alone",
            &directory,
            Some(&history),
        ) {
            return;
        }
        let key = |name: &str| benchmark::key("ovcs", "shape", name);
        std::fs::write(&history, benchmark::empty_history().to_string()).unwrap();
        for push_number in 1..=3 {
            push(&directory, &history, &format!("good{push_number}"), 60.0);
        }
        // The tally's seconds accepted: no-baseline and recorded anew; the time per ballot
        // keeps its recorded runs.
        std::thread::sleep(Duration::from_millis(5));
        let created = chrono::Utc::now().to_rfc3339();
        std::env::set_var(ACCEPT_VARIABLE, format!(" {} ,", key(metrics::TALLY)));
        std::env::set_var(ACCEPT_BEFORE_VARIABLE, &created);
        let (message, run) = push(&directory, &history, "accepted", 84.0);
        assert_eq!(message, "", "{message}");
        assert_eq!(
            verdicts(&run, "ScalingTally")[metrics::TALLY],
            "no-baseline"
        );
        let written: Json =
            serde_json::from_str(&std::fs::read_to_string(&history).unwrap()).unwrap();
        let values = |name: &str| -> Vec<f64> {
            benchmark::recorded(&written, &key(name))
                .iter()
                .map(|recorded| recorded.value)
                .collect()
        };
        assert_eq!(values(metrics::TALLY), [84.0]);
        assert_eq!(values(metrics::TALLY_PER_BALLOT)[..3], [6.0, 6.0, 6.0]);
        // Judged against the new level once it holds three recorded runs.
        std::env::set_var(ACCEPT_VARIABLE, "");
        for (commit, verdict) in [
            ("after1", "no-baseline"),
            ("after2", "no-baseline"),
            ("after3", "within"),
        ] {
            let (message, run) = push(&directory, &history, commit, 84.0);
            assert_eq!(message, "", "{message}");
            assert_eq!(verdicts(&run, "ScalingTally")[metrics::TALLY], verdict);
        }
        // Review round 12 (4): a re-run of the accepting dispatch, days later, dropped the
        // key's values again, those recorded since at the new level too. With the accepting
        // run's creation it drops only what was recorded before it: none of them.
        std::env::set_var(ACCEPT_VARIABLE, key(metrics::TALLY));
        std::env::set_var(ACCEPT_BEFORE_VARIABLE, &created);
        let (message, run) = push(&directory, &history, "rerun", 84.0);
        assert_eq!(message, "", "{message}");
        assert_eq!(verdicts(&run, "ScalingTally")[metrics::TALLY], "within");
        let written: Json =
            serde_json::from_str(&std::fs::read_to_string(&history).unwrap()).unwrap();
        assert_eq!(benchmark::recorded(&written, &key(metrics::TALLY)).len(), 5);
        // A time that is not one fails the case rather than guess what to drop.
        std::env::set_var(ACCEPT_BEFORE_VARIABLE, "yesterday");
        let (message, _) = push(&directory, &history, "garbled", 84.0);
        assert!(message.contains("is not an RFC 3339 time"), "{message}");
        std::env::set_var(ACCEPT_VARIABLE, "");
        std::env::set_var(ACCEPT_BEFORE_VARIABLE, "");
        let (message, _) = push(&directory, &history, "slower", 84.0 * 1.3);
        assert!(message.contains("tally_seconds"), "{message}");
    }

    /// Review round 10 (3): a round's level was the CPU between the samples within it over
    /// the time between them, so a one-second burst between samples 2.2 s apart read at twice
    /// its share, and the best of three rounds took the inflated one: a stack bursting two
    /// cores for a second every five failed one case in ten as too noisy. The CPU time is
    /// interpolated at the round's ends: within a ninth of a core of the burst's 0.4 here,
    /// wherever the round and the sampler fall.
    #[test]
    fn a_short_burst_is_read_at_its_share_of_the_round() {
        // Two cores for the first second of every five (µs of CPU time by ms).
        let used = |at: u64| (at / 5_000) * 2_000_000 + 2_000 * (at % 5_000).min(1_000);
        let gaps = [1_100, 1_250, 1_400, 1_180, 1_330, 1_120, 1_390];
        let round_ms = (benchmark::MULTI_ROUND_SECONDS * 1000.0) as u64;
        let mut worst: f64 = 0.0;
        for phase in (0..5_000).step_by(97) {
            let mut samples = String::from("#\tinterval\t1\n#\tidle\tgraphql-engine\n");
            let mut at = 100_000 + phase;
            for gap in gaps.iter().cycle().take(40) {
                samples.push_str(&format!("{at}\tgraphql-engine\tcpu\t{}\n", used(at)));
                at += gap;
            }
            for offset in (0..5_000).step_by(211) {
                let start_ms = 110_000 + offset;
                let rounds = [benchmark::Round {
                    start_ms,
                    end_ms: start_ms + round_ms,
                    rate: 92_000.0,
                }];
                let level = round_levels(&samples, &rounds)[0].stack.unwrap();
                worst = worst.max((level - 0.4).abs());
            }
        }
        assert!(worst < 0.12, "{worst}");
    }

    /// Review round 9 (2): the all-core rate was the fastest of its rounds, corrected by the
    /// stack's level over the whole calibration. A bursty idle stack's fastest round is the
    /// one it paused in, so the correction over-corrected it (by 13% here). Each round is
    /// corrected by the stack's level during it.
    #[test]
    fn the_all_core_rate_is_corrected_round_by_round() {
        let start = 1_000_000_u64;
        let levels = [0.97, 0.04, 0.5];
        let round_ms = (benchmark::MULTI_ROUND_SECONDS * 1000.0) as u64;
        // The stack's CPU time (µs) by `at`: each round's level over the part of it before.
        let used = |at: u64| -> f64 {
            levels
                .iter()
                .enumerate()
                .map(|(index, level)| {
                    let from = start + index as u64 * round_ms;
                    let to = (from + round_ms).min(at);
                    level * to.saturating_sub(from) as f64 * 1000.0
                })
                .sum()
        };
        // The sampler's rounds 1.25 s apart, as every core signing stretches them (on the
        // rounds' ends: [`a_short_burst_is_read_at_its_share_of_the_round`] interpolates).
        let mut samples = String::from("#\tinterval\t1\n#\tidle\tgraphql-engine\n");
        let mut at = start;
        while at <= start + 3 * round_ms {
            samples.push_str(&format!("{at}\tgraphql-engine\tcpu\t{}\n", used(at) as u64));
            at += 1_250;
        }
        // 23,000 signatures per second on each core the stack left free.
        let rounds: Vec<benchmark::Round> = (0..3_u64)
            .map(|index| benchmark::Round {
                start_ms: start + index * round_ms,
                end_ms: start + (index + 1) * round_ms,
                rate: 23_000.0 * (4.0 - levels[index as usize]),
            })
            .collect();
        let levelled = round_levels(&samples, &rounds);
        for (round, level) in levelled.iter().zip(levels) {
            assert!((round.stack.unwrap() - level).abs() < 1e-6, "{levelled:?}");
        }
        let during = stack_over(&samples, start, start + 3 * round_ms, round_ms).unwrap();
        let calibrated = Calibrated {
            quiet: Quiet::none(),
            rates: rates(9_500.0, 23_000.0 * 3.96),
            during: Some(during),
            rounds: levelled,
        };
        let whole = free_rates(&calibrated.rates, Some(during), 4).multi;
        assert!(whole > 92_000.0 * 1.12, "{whole}");
        assert!(
            (calibrated.free().multi - 92_000.0).abs() < 1.0,
            "{:?}",
            calibrated.free()
        );
        assert!(calibrated.corrected_per_round());
        assert!(calibrated.round_notes("before the case's work").is_empty());
        // The samples at `offsets` (ms from the first round's start) alone.
        let sampled = |offsets: &[u64]| -> Calibrated {
            let mut text = String::from("#\tinterval\t1\n#\tidle\tgraphql-engine\n");
            for offset in offsets {
                let at = start + offset;
                text.push_str(&format!("{at}\tgraphql-engine\tcpu\t{}\n", used(at) as u64));
            }
            Calibrated {
                rounds: round_levels(&text, &rounds),
                ..calibrated.clone()
            }
        };
        let every = |from: u64, to: u64| -> Vec<u64> { (from..=to).step_by(1_250).collect() };
        // Review rounds 11 (3) and 12 (2): a gap of 3.75 s in the sampler's rounds across the
        // first two rounds' shared end left both without a level, and with one round left the
        // case failed. The CPU time is cumulative: the gap's CPU is spread over the two rounds
        // by their share of its time, both keep a level, and the gap is said.
        let offsets: Vec<u64> = every(0, 15_000)
            .into_iter()
            .filter(|offset| !(3_750 < *offset && *offset < 7_500))
            .collect();
        let gap = sampled(&offsets);
        assert!(
            gap.rounds.iter().all(|round| round.stack.is_some()),
            "{:?}",
            gap.rounds
        );
        assert_eq!(gap.rounds[0].gap_ms, 3_750);
        assert_eq!(gap.rounds[1].gap_ms, 3_750);
        assert!(gap.corrected_per_round());
        assert_eq!(gap.unsampled("before the case's work", true), None);
        assert!(
            (gap.free().multi / 92_000.0 - 1.0).abs() < 0.05,
            "{:?}",
            gap.free()
        );
        // Review round 13 (1): a level spread over a gap may carry part of a burst from
        // outside its round, so such a calibration's case is judged and never recorded.
        assert!(gap.spreads_a_gap());
        let notes = gap.round_notes("before the case's work");
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(
            notes[0].contains("round 1 before the case's work ended in a gap of 3.8 s"),
            "{notes:?}"
        );
        // A sampler that started after the first round began: that round is dropped, said,
        // and the other two correct the rate.
        let late = sampled(&every(1_250, 15_000));
        assert_eq!(late.rounds[0].stack, None);
        assert!(!late.spreads_a_gap());
        assert!(late.corrected_per_round());
        assert!(
            (late.free().multi - 92_000.0).abs() < 1.0,
            "{:?}",
            late.free()
        );
        let notes = late.round_notes("before the case's work");
        assert!(
            notes[0].contains("round 1 before the case's work had no samples"),
            "{notes:?}"
        );
        // Samples of the middle round alone: too few rounds remain, no correction round by
        // round, which CI fails on.
        let unsampled = sampled(&every(3_750, 11_250));
        assert_eq!(
            unsampled
                .rounds
                .iter()
                .filter(|round| round.stack.is_some())
                .count(),
            1
        );
        assert!(!unsampled.corrected_per_round());
        let reason = unsampled.unsampled("before the case's work", true).unwrap();
        assert!(
            reason.contains("during enough of the runner's all-core calibration rounds"),
            "{reason}"
        );
        assert_eq!(unsampled.unsampled("before the case's work", false), None);
    }

    /// Review round 9 (3): without samples of the calibration the stack's level when the
    /// wait ended stood in for its level during it, unsaid. CI fails on it.
    #[test]
    fn ci_fails_a_calibration_no_sample_covered() {
        let calibrated = Calibrated {
            quiet: Quiet {
                cores: Some(0.3),
                idle: Some(true),
                ..Quiet::none()
            },
            rates: rates(9_500.0, 92_000.0),
            during: None,
            rounds: vec![RoundLevel {
                rate: 92_000.0,
                stack: None,
                gap_ms: 0,
            }],
        };
        assert_eq!(calibrated.stack(), Some(0.3));
        assert_eq!(calibrated.unsampled("before the case's work", false), None);
        let reason = calibrated
            .unsampled("before the case's work", true)
            .unwrap();
        assert!(
            reason.contains("while the runner was calibrated before the case's work"),
            "{reason}"
        );
    }

    /// Review round 9 (C): a wait that timed out busy with a container unsampled only
    /// warned on a pull request. The missing sample fails under STEP_E2E_REQUIRE_TOOLS=1.
    #[test]
    fn ci_fails_a_busy_wait_with_an_unsampled_container() {
        let quiet = Quiet {
            idle: Some(false),
            cores: Some(1.5),
            unknown: vec!["minio".into()],
            ..Quiet::none()
        };
        let reason = quiet.unsampled("before the case's work", true).unwrap();
        assert!(reason.contains("No CPU sample of minio"), "{reason}");
        assert_eq!(quiet.unsampled("before the case's work", false), None);
    }

    /// Review round 9 (B): a first calibration after the work, busy, that was taken again
    /// on an idle stack still failed the case (or warned) though nothing was judged with it.
    #[test]
    fn only_the_calibrations_judged_with_give_busy_reasons() {
        let calibrated = |during: f64| Calibrated {
            quiet: Quiet {
                cores: Some(0.2),
                idle: Some(true),
                ..Quiet::none()
            },
            rates: rates(9_500.0, 92_000.0),
            during: Some(during),
            rounds: Vec::new(),
        };
        let (before, first, again) = (calibrated(0.2), calibrated(1.6), calibrated(0.2));
        let waits = [
            (&before, "before the case's work"),
            (&first, "after the case's work"),
            (&again, "when calibrated again after the case's work"),
        ];
        assert_eq!(busy_reasons(&waits), Busy::default());
        let reasons = busy_reasons(&waits[..2]).reasons;
        assert!(
            reasons[0].contains("1.60 cores while the runner was calibrated after"),
            "{reasons:?}"
        );
    }

    /// Review round 10 (6): the first calibration after the work, taken again, still failed
    /// its case when no sample covered it, though nothing is judged with it.
    #[test]
    fn only_the_calibrations_judged_with_must_be_sampled() {
        let calibrated = |during: Option<f64>| Calibrated {
            quiet: Quiet {
                cores: Some(0.2),
                idle: Some(true),
                ..Quiet::none()
            },
            rates: rates(9_500.0, 92_000.0),
            during,
            rounds: vec![RoundLevel {
                rate: 92_000.0,
                stack: during,
                gap_ms: 0,
            }],
        };
        let (before, first, again) = (
            calibrated(Some(0.2)),
            calibrated(None),
            calibrated(Some(0.2)),
        );
        let waits = [
            (&before, "before the case's work"),
            (&first, "after the case's work"),
            (&again, "when calibrated again after the case's work"),
        ];
        assert_eq!(unsampled_reasons(&waits, true), Vec::<String>::new());
        let reasons = unsampled_reasons(&waits[..2], true);
        assert_eq!(reasons.len(), 1, "{reasons:?}");
        assert!(reasons[0].contains("after the case's work"), "{reasons:?}");
        assert_eq!(unsampled_reasons(&waits[..2], false), Vec::<String>::new());
    }

    /// Review rounds 9 (A), 10 (2) and 11 (2): under STEP_ROBOT_BENCHMARK_BUSY=warn a busy
    /// calibration that drifted failed the case as a noisy runner; round 9 made any drift
    /// beside any busy calibration warn, so a stack left spinning 1.6 cores after the work
    /// unjudged every value and passed; round 10 excused only the all-core rate's drift, so
    /// a one-core drift after a stack busy before the work alone failed the 10,000-ballot
    /// case, and the 100,000-ballot case on its marginal cost. The drift of either rate
    /// warns when the stack was busy before the work alone, and fails when it was busy after.
    #[test]
    fn warn_mode_excuses_the_drift_of_a_stack_busy_before_the_work_alone() {
        let (_keep, directory) = test_directory();
        if !crate::test_support::in_child(
            module_path!(),
            "warn_mode_excuses_the_drift_of_a_stack_busy_before_the_work_alone",
            &[
                ("STEP_E2E_OUTPUT_DIR", directory.join("out").as_os_str()),
                ("STEP_E2E_PRODUCT", std::ffi::OsStr::new("ovcs")),
                ("STEP_ROBOT_BENCHMARK_HISTORY", std::ffi::OsStr::new("")),
                ("STEP_E2E_REQUIRE_TOOLS", std::ffi::OsStr::new("")),
                (BUSY_VARIABLE, std::ffi::OsStr::new("warn")),
                ("STEP_ROBOT_TEST_DIRECTORY", directory.as_os_str()),
            ],
        ) {
            return;
        }
        let busy = |before: bool, after: bool| Busy {
            reasons: vec!["busy".into()],
            before,
            after,
        };
        assert!(busy(true, false).excuses_drift());
        assert!(!busy(true, true).excuses_drift());
        assert!(!busy(false, true).excuses_drift());
        // The stack spins 1.6 cores before the 10,000-ballot case's work and is idle after
        // it (the case's work rewrites the samples): the one-core rate's drift warns, naming
        // the tally it leaves unjudged, and the 100,000-ballot case's marginal cost is
        // excused. Review round 12 (3): the 10,000-ballot case then had no normalised value
        // judged and passed on nothing; it fails, in warn mode too, with an error the
        // workflow annotates.
        let memory = directory
            .join("out")
            .join(benchmark::DIRECTORY)
            .join(benchmark::MEMORY_FILE);
        let memory_100k = memory.clone();
        let quiet_after = move |case: &mut Case| {
            std::fs::write(&memory, samples_with_engine(0.1, &[])).unwrap();
            the_10k_tally(case);
        };
        let (messages, run, history) = run_cases(
            &directory,
            &samples_with_engine(1.6, &[]),
            vec![
                (
                    Profile::ScalingTally,
                    Box::new(quiet_after),
                    vec![
                        rates(9_500.0, 92_000.0),
                        rates(8_000.0, 92_000.0),
                        rates(8_000.0, 92_000.0),
                    ],
                    true,
                ),
                (
                    Profile::FullTally,
                    Box::new(the_100k_tally),
                    vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)],
                    true,
                ),
            ],
        );
        assert!(
            messages[0].contains("Nothing of the case's normalised values was judged")
                && messages[0].contains(metrics::TALLY),
            "{messages:?}"
        );
        assert_eq!(messages[1], "", "{messages:?}");
        assert!(
            run["cases"][0]["errors"][0]
                .as_str()
                .is_some_and(|error| error.contains("a case judged on nothing fails")),
            "{run}"
        );
        let warnings = run["cases"][0]["warnings"].to_string();
        assert!(
            warnings.contains("beside a stack busy before the work moved by more than the 10%")
                && warnings.contains(&format!(
                    "normalised values {} are unjudged",
                    metrics::TALLY
                )),
            "{warnings}"
        );
        let summary = benchmark::summary(&run);
        assert!(
            summary.contains("**Nothing judged (failed):**")
                && summary.contains("- ScalingTally: Nothing of the case's normalised values"),
            "{summary}"
        );
        assert_eq!(verdicts(&run, "ScalingTally")[metrics::TALLY], "unjudged");
        assert!(
            !verdicts(&run, "FullTally").contains_key(metrics::TALLY_MARGINAL),
            "{run}"
        );
        assert!(recorded_keys(&history).is_empty(), "{history}");
        // A case the drift leaves a judged value passes with the warning. No case of the
        // suite has judged values on both rates (its all-core times are report-only), so the
        // key ceremony is made an all-core one here: the all-core rate drifts, it is unjudged
        // and named, and the tally on one core is still judged.
        *SESSION.lock().unwrap() = None;
        let quiet_after_100k = move |case: &mut Case| {
            std::fs::write(&memory_100k, samples_with_engine(0.1, &[])).unwrap();
            the_100k_tally(case);
            case.values
                .retain(|(metric, _)| metric.name != metrics::KEY_CEREMONY);
            let mut ceremony = Metric::capped_time(metrics::KEY_CEREMONY, Unit::Seconds, 15.0);
            ceremony.kind = Kind::Normalised(Calibration::MultiCore);
            case.record(ceremony, 25.4);
        };
        let (messages, run, _) = run_cases(
            &directory,
            &samples_with_engine(1.6, &[]),
            vec![(
                Profile::FullTally,
                Box::new(quiet_after_100k),
                vec![
                    rates(9_500.0, 92_000.0),
                    rates(9_500.0, 70_000.0),
                    rates(9_500.0, 70_000.0),
                ],
                true,
            )],
        );
        assert_eq!(messages, [""], "{messages:?}");
        assert_eq!(run["cases"][0]["errors"], json!([]), "{run}");
        let warnings = run["cases"][0]["warnings"].to_string();
        assert!(
            warnings.contains(&format!(
                "normalised values {} are unjudged",
                metrics::KEY_CEREMONY
            )),
            "{warnings}"
        );
        let judged = verdicts(&run, "FullTally");
        assert_eq!(judged[metrics::KEY_CEREMONY], "unjudged");
        assert_eq!(judged[metrics::TALLY], "no-baseline");
        // The stack spins 1.6 cores before and after the work: the drift fails the case as too
        // noisy, in warn mode as on a push, whichever rate moved.
        for policy in ["warn", "fail"] {
            let cases = [
                (
                    Profile::FullTally,
                    the_100k_tally as fn(&mut Case),
                    vec![
                        rates(9_500.0, 92_000.0),
                        rates(8_000.0, 92_000.0),
                        rates(8_000.0, 92_000.0),
                    ],
                ),
                (
                    Profile::CastLoad,
                    the_load,
                    vec![
                        rates(9_500.0, 92_000.0),
                        rates(9_500.0, 70_000.0),
                        rates(9_500.0, 70_000.0),
                    ],
                ),
            ];
            for (profile, fill, drifting) in cases {
                *SESSION.lock().unwrap() = None;
                std::env::set_var(BUSY_VARIABLE, policy);
                let (messages, _, history) = run_cases(
                    &directory,
                    &samples_with_engine(1.6, &[]),
                    vec![(profile, Box::new(fill), drifting, true)],
                );
                assert!(messages[0].contains("too noisy"), "{policy}: {messages:?}");
                assert!(recorded_keys(&history).is_empty(), "{history}");
            }
        }
    }

    /// Review round 9 (E, F): the noisy runner's message gave the corrected rates as the
    /// ones signed, and an all-core value whose calibrations had no correction (no CPU
    /// sample of the rounds) was still marked corrected in the history.
    #[test]
    fn an_uncorrected_all_core_value_is_not_marked_corrected() {
        let (_keep, directory) = test_directory();
        let history = directory.join("history.json");
        if !child(
            "an_uncorrected_all_core_value_is_not_marked_corrected",
            &directory,
            Some(&history),
        ) {
            return;
        }
        std::fs::write(&history, benchmark::empty_history().to_string()).unwrap();
        // Memory samples without a CPU column.
        let now = now_ms();
        let mut samples = String::from("#\tinterval\t1\n#\tservice\twindmill\t0\n");
        for second in 0..=90_u64 {
            let at = now - 30_000 + second * 1000;
            samples.push_str(&format!("{at}\twindmill\t1\t0\t0\t-\n"));
        }
        let steady = vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        let (messages, _, recorded) = run_cases(
            &directory,
            &samples,
            vec![(Profile::CastLoad, Box::new(the_load), steady, true)],
        );
        assert_eq!(messages, [""], "{messages:?}");
        let casts = recorded["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| {
                entry["key"] == benchmark::key("ovcs", "shape", metrics::CASTS_PER_SECOND)
            })
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(casts.len(), 1, "{recorded}");
        assert!(
            casts[0].get(benchmark::STACK_CORRECTED).is_none(),
            "{casts:?}"
        );
        // The noisy runner names the all-core rates as corrected, with what was measured.
        *SESSION.lock().unwrap() = None;
        let (messages, _, _) = run_cases(
            &directory,
            &samples_with_engine(1.0, &[]),
            vec![(
                Profile::CastLoad,
                Box::new(the_load),
                vec![
                    rates(9_500.0, 69_000.0),
                    rates(9_500.0, 55_000.0),
                    rates(9_500.0, 55_000.0),
                ],
                true,
            )],
        );
        assert!(
            messages[0].contains(
                "all cores from 92000 to 73333 signatures per second on the cores the stack left \
                 free (measured 69000 beside 1.00 of the stack's cores and 55000 beside 1.00 of \
                 the stack's cores)"
            ),
            "{messages:?}"
        );
    }

    /// A history of casts per second recorded on an idle stack at 92,000 all-core signatures
    /// per second, three times, with `corrected` saying whether its calibrations were on the
    /// cores the stack left free.
    fn cast_history(corrected: bool) -> Json {
        let entries: Vec<Json> = (0..3)
            .flat_map(|index| {
                [(metrics::CASTS_PER_SECOND, 39.5), (metrics::CAST_P50, 75.0)].map(
                    |(name, value)| {
                        let mut entry = json!({
                            "key": benchmark::key("ovcs", "shape", name),
                            "value": value,
                            "calibration": 92_000.0,
                            "commit": format!("c{index}"),
                            "recorded_at": "2026-12-19T00:00:00Z",
                        });
                        if corrected {
                            entry[benchmark::STACK_CORRECTED] = json!(benchmark::STACK_CORRECTION);
                        }
                        entry
                    },
                )
            })
            .collect();
        json!({"version": benchmark::VERSION, "entries": entries})
    }

    /// Review round 8: a load the stack kept up under the idle bound at both calibrations
    /// lowered the all-core rate the history was scaled to: on four cores, 1.1 cores of it
    /// let the casts per second drop by 35% unseen. The all-core rate is taken on the cores
    /// the stack left free.
    #[test]
    fn a_steady_load_under_the_bound_does_not_hide_a_slower_load_case() {
        let (_keep, directory) = test_directory();
        let history = directory.join("history.json");
        if !child(
            "a_steady_load_under_the_bound_does_not_hide_a_slower_load_case",
            &directory,
            Some(&history),
        ) {
            return;
        }
        std::fs::write(&history, cast_history(true).to_string()).unwrap();
        // The stack keeps 1.1 of the four cores busy: the signers have 2.9 of them.
        let loaded = 92_000.0 * 2.9 / 4.0;
        let slower = |case: &mut Case| {
            the_load(case);
            for (metric, value) in &mut case.values {
                if metric.name == metrics::CASTS_PER_SECOND {
                    *value = 39.5 * 0.65;
                }
            }
        };
        let (messages, run, _) = run_cases(
            &directory,
            &samples_with_engine(1.1, &[]),
            vec![(
                Profile::CastLoad,
                Box::new(slower),
                vec![rates(9_500.0, loaded), rates(9_500.0, loaded)],
                true,
            )],
        );
        assert!(
            messages[0].contains("casts_per_second") && messages[0].contains("worse"),
            "{messages:?}"
        );
        let calibration = &run["cases"][0]["calibration"]["before"];
        assert!(
            (calibration["multi"].as_f64().unwrap() - 92_000.0).abs() < 1.0,
            "{calibration}"
        );
        assert_eq!(calibration["multi_measured"], json!(loaded));
        assert_eq!(calibration["stack_cores"], json!(1.1));
        // The same case at its recorded speed passes.
        *SESSION.lock().unwrap() = None;
        let (messages, _, recorded) = run_cases(
            &directory,
            &samples_with_engine(1.1, &[]),
            vec![(
                Profile::CastLoad,
                Box::new(the_load),
                vec![rates(9_500.0, loaded), rates(9_500.0, loaded)],
                true,
            )],
        );
        assert_eq!(messages, [""]);
        let corrected = recorded["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| {
                entry["key"] == benchmark::key("ovcs", "shape", metrics::CASTS_PER_SECOND)
            })
            .all(|entry| entry[benchmark::STACK_CORRECTED] == benchmark::STACK_CORRECTION);
        assert!(corrected, "{recorded}");
        // All-core values recorded before the correction are not compared with it.
        *SESSION.lock().unwrap() = None;
        std::fs::write(&history, cast_history(false).to_string()).unwrap();
        let (messages, run, _) = run_cases(
            &directory,
            &samples_with_engine(1.1, &[]),
            vec![(
                Profile::CastLoad,
                Box::new(slower),
                vec![rates(9_500.0, loaded), rates(9_500.0, loaded)],
                true,
            )],
        );
        assert_eq!(messages, [""]);
        assert_eq!(
            verdicts(&run, "CastLoad")[metrics::CASTS_PER_SECOND],
            "no-baseline"
        );
    }

    #[test]
    fn the_all_core_rate_is_taken_on_the_cores_the_stack_left_free() {
        let measured = rates(9_500.0, 69_000.0);
        let free = free_rates(&measured, Some(1.0), 4);
        assert!((free.multi - 92_000.0).abs() < 1e-6);
        assert_eq!(free.single, 9_500.0);
        // No more than the idle bound counts: a busy stack's calibration is no measure.
        let capped = free_rates(&measured, Some(3.5), 4);
        assert!((capped.multi - 69_000.0 * 4.0 / (4.0 - 1.2)).abs() < 1e-6);
        assert_eq!(free_rates(&measured, None, 4), measured);
        // A load the stack took up only while the rates were measured is corrected too, and
        // past the idle bound it is a busy calibration.
        let calibrated = |waited: Option<f64>, during: Option<f64>| Calibrated {
            quiet: Quiet {
                cores: waited,
                idle: Some(true),
                ..Quiet::none()
            },
            rates: measured,
            during,
            rounds: Vec::new(),
        };
        assert_eq!(calibrated(Some(0.1), Some(1.0)).stack(), Some(1.0));
        // A level that fell by the time the rates were measured: only what was there counts.
        assert_eq!(calibrated(Some(2.8), Some(0.4)).stack(), Some(0.4));
        assert!((calibrated(Some(0.1), Some(1.0)).free().multi - 92_000.0).abs() < 1e-6);
        assert_eq!(calibrated(Some(0.1), None).stack(), Some(0.1));
        assert_eq!(calibrated(Some(0.1), Some(1.0)).busy_during("before"), None);
        let busy = calibrated(Some(0.1), Some(1.3))
            .busy_during("before")
            .unwrap();
        assert!(
            busy.contains("1.30 cores while the runner was calibrated before"),
            "{busy}"
        );
    }

    /// Review round 8: the calibration before a case's work took a level the previous
    /// case's work was still winding down from. It waits until the level stops falling.
    #[test]
    fn the_calibration_before_the_work_waits_for_a_settled_level() {
        let now = 1_000_000_u64;
        // Hasura at 1.0 core until 5 s ago, then at 0.1.
        let samples = |falling: bool| {
            let mut text = String::from("#\tinterval\t1\n#\tidle\tgraphql-engine\n");
            let mut used = 0.0;
            for second in -30..=0_i64 {
                let at = (now as i64 + second * 1000) as u64;
                text.push_str(&format!("{at}\tgraphql-engine\tcpu\t{}\n", used as u64));
                used += if falling && second < -5 { 1.0e6 } else { 0.1e6 };
            }
            text
        };
        assert!(!settled(&samples(true), now, 5_000, 0.3));
        assert!(settled(&samples(false), now, 5_000, 0.3));
        // A steady level is settled however high: the idle bound judges it.
        assert!(settled(&samples(true), now - 8_000, 5_000, 0.3));
    }

    /// Review round 7: the bound was one core whatever the runner, never
    /// scaled on four cores or fewer, and only with the one-core rate on more.
    /// It is a share of the runner's cores, measured on CI's four-core runners.
    #[test]
    fn the_idle_bound_is_a_share_of_the_runners_cores() {
        assert!((idle_threshold(4) - 4.0 * IDLE_SHARE).abs() < 1e-9);
        assert!((idle_threshold(16) - 16.0 * IDLE_SHARE).abs() < 1e-9);
        assert!((idle_threshold(0) - IDLE_SHARE).abs() < 1e-9);
        // The highest idle level CI's runners showed passes, a third of the runner does not.
        assert!(0.97 < idle_threshold(4) && idle_threshold(4) < 4.0 / 3.0);
        assert!((idle_threshold(16) - 4.0 * idle_threshold(4)).abs() < 1e-9);
    }

    /// Review round 7: nothing bounded how far the stack's idle level moved
    /// between a case's calibrations.
    #[test]
    fn an_idle_level_that_moved_between_the_calibrations_fails_the_case() {
        let at = |cores: Option<f64>| Quiet {
            cores,
            idle: Some(true),
            ..Quiet::none()
        };
        let bound = IDLE_CHANGE_SHARE * 4.0;
        let moved = idle_change(&at(Some(0.0)), &at(Some(bound + 0.01)), 4).unwrap();
        assert!(moved.contains("of the runner's 4 cores"), "{moved}");
        // Review round 8: a level that fell (the work of the case before had not finished
        // when it calibrated before its own) failed the case too. Only a rise does.
        assert_eq!(idle_change(&at(Some(0.9)), &at(Some(0.15)), 4), None);
        assert_eq!(
            idle_change(&at(Some(0.1)), &at(Some(0.1 + bound * 0.9)), 4),
            None
        );
        // The same change is a smaller share of a larger runner.
        assert_eq!(
            idle_change(&at(Some(0.0)), &at(Some(bound + 0.01)), 16),
            None
        );
        // Unknown levels say nothing here (the waits fail on them).
        assert_eq!(idle_change(&at(None), &at(Some(3.0)), 4), None);
        // The calibration after the work waits for the level before it, plus the change
        // allowed, never past the idle bound.
        assert!((after_threshold(&at(Some(0.0)), 4) - bound).abs() < 1e-9);
        assert!((after_threshold(&at(Some(0.7)), 4) - idle_threshold(4)).abs() < 1e-9);
        assert!((after_threshold(&at(None), 4) - idle_threshold(4)).abs() < 1e-9);
    }

    /// Review round 7: on a pull request's runner a busy calibration warns
    /// (STEP_ROBOT_BENCHMARK_BUSY=warn): the case is judged as measured and
    /// records nothing.
    #[test]
    fn a_busy_stack_only_warns_where_the_workflow_says_so() {
        let (_keep, directory) = test_directory();
        if !crate::test_support::in_child(
            module_path!(),
            "a_busy_stack_only_warns_where_the_workflow_says_so",
            &[
                ("STEP_E2E_OUTPUT_DIR", directory.join("out").as_os_str()),
                ("STEP_E2E_PRODUCT", std::ffi::OsStr::new("ovcs")),
                ("STEP_ROBOT_BENCHMARK_HISTORY", std::ffi::OsStr::new("")),
                ("STEP_E2E_REQUIRE_TOOLS", std::ffi::OsStr::new("")),
                (BUSY_VARIABLE, std::ffi::OsStr::new("warn")),
                ("STEP_ROBOT_TEST_DIRECTORY", directory.as_os_str()),
            ],
        ) {
            return;
        }
        let steady = || vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        let (messages, run, history) = run_cases(
            &directory,
            &samples_with_engine(1.5, &[]),
            vec![(
                Profile::ScalingTally,
                Box::new(the_10k_tally),
                steady(),
                true,
            )],
        );
        assert_eq!(messages, [""]);
        assert_eq!(run["cases"][0]["idle"]["before"]["idle"], false);
        assert!(recorded_keys(&history).is_empty(), "{history}");
    }

    /// Review round 5: the marginal cost was silently excused when the
    /// 10,000-ballot case did not finish, and an unjudged one fed it.
    /// Review rounds 9 and 10: every time quantised by the beat (each family: the seconds
    /// of a task, a time per ballot, the phases and the marginal cost) passes one quantum
    /// after its recorded runs scaled to this runner, recorded on a faster runner or on a
    /// slower one, and fails 30% slower. A time of its own is credited towards its recorded
    /// median by up to one quantum; the marginal cost, whose ticks cancel, is not.
    #[test]
    fn every_ticked_time_passes_one_tick_late_and_fails_thirty_percent_slower() {
        use metrics::*;
        let seconds = TICK_SECONDS + POLL_SECONDS;
        let ticked =
            |name: &str, unit: Unit, quantum: f64| Metric::capped_time(name, unit, quantum);
        let phase = |ballots: i64| {
            let phases = Phases {
                mixing: Some(1.39 * ballots as f64 / 1000.0),
                decryption: None,
                results: None,
            };
            phase_metrics(&phases, ballots).remove(0)
        };
        let (mixing, mixed) = phase(100_000);
        let tally = |seconds: f64, ballots: i64| Tallied {
            seconds,
            ballots,
            calibration: 10_000.0,
        };
        let (marginal_cost, marginal_quantum) =
            marginal(&tally(53.3, 10_000), &tally(249.0, 100_000)).unwrap();
        let families = [
            // The 10,000-ballot tally: about six ticks.
            (ticked(TALLY, Unit::Seconds, seconds), 91.5, seconds),
            // The 100,000-ballot tally: work the runner's speed scales.
            (ticked(TALLY, Unit::Seconds, seconds), 250.0, seconds),
            (
                ticked(RESULTS_DOCUMENTS, Unit::Seconds, seconds),
                75.0,
                seconds,
            ),
            (
                ticked(TALLY_PER_BALLOT, Unit::Milliseconds, seconds / 100.0),
                2.49,
                seconds / 100.0,
            ),
            (mixing, mixed, TICK_SECONDS / 100.0),
            (
                Metric::capped_difference(TALLY_MARGINAL, Unit::Milliseconds, marginal_quantum),
                marginal_cost,
                marginal_quantum,
            ),
        ];
        // Recorded on a runner 15% faster than this one, and on one 15% slower (CI's
        // one-core rates span 8,000 to 12,800).
        let runners = [(11_500.0, 10_000.0), (10_000.0, 11_500.0)];
        for (metric, value, quantum) in &families {
            let credited = metric.name != TALLY_MARGINAL;
            for (then, now) in runners {
                let recorded = vec![
                    Recorded {
                        value: *value,
                        calibration: Some(then),
                    };
                    3
                ];
                let judged =
                    |value: f64| benchmark::judge(metric, value, Some(now), &recorded, 0.0).verdict;
                let scaled = value * then / now;
                let name = &metric.name;
                // One quantum after the recorded runs scaled to this runner passes; so
                // does one after them as recorded while the runners differ by less than the
                // credit (only for a time of its own, whose ticks do not scale).
                assert_eq!(
                    judged(scaled + quantum),
                    Verdict::Within,
                    "{name} at {then}/{now}"
                );
                if credited && value - scaled <= *quantum {
                    assert_eq!(
                        judged(value + quantum - 1e-9),
                        Verdict::Within,
                        "{name} {value} at {then}/{now}"
                    );
                }
                let baseline = value.max(scaled);
                assert_eq!(
                    judged(baseline * 1.3),
                    Verdict::Slower,
                    "{name} at {then}/{now}"
                );
            }
        }
        // Review round 10: the credit towards the recorded median was the runners' whole
        // difference. On a runner 15% faster, a 100,000-ballot tally 22% (and 25%) slower than
        // its recorded runs scaled passed, as did a marginal cost 25% slower; one tick late
        // as recorded (266 s against 217 s scaled) passed too. It is now at most a quantum,
        // and none for the marginal cost (on a runner 20% faster
        // too, where the 10.1 review let 31% and 44% through).
        for now in [11_500.0, 12_000.0] {
            for (metric, value, _) in [&families[1], &families[5]] {
                let recorded = vec![
                    Recorded {
                        value: *value,
                        calibration: Some(10_000.0),
                    };
                    3
                ];
                let judged =
                    |value: f64| benchmark::judge(metric, value, Some(now), &recorded, 0.0).verdict;
                let scaled = value * 10_000.0 / now;
                for slower in [1.22, 1.25] {
                    assert_eq!(
                        judged(scaled * slower),
                        Verdict::Slower,
                        "{} {slower} at {now}",
                        metric.name
                    );
                }
            }
        }
        let (then, now) = (10_000.0, 11_500.0);
        let (tally, value, quantum) = &families[1];
        let recorded = vec![
            Recorded {
                value: *value,
                calibration: Some(then),
            };
            3
        ];
        assert_eq!(
            benchmark::judge(tally, value + quantum, Some(now), &recorded, 0.0).verdict,
            Verdict::Slower
        );
        // A key ceremony of 24 s is more than half a tick of waiting: one tick late passes
        // and two fail.
        let ceremony = ticked(KEY_CEREMONY, Unit::Seconds, seconds);
        for (then, now) in runners {
            let recorded = vec![
                Recorded {
                    value: 24.0,
                    calibration: Some(then),
                };
                3
            ];
            let judged =
                |value: f64| benchmark::judge(&ceremony, value, Some(now), &recorded, 0.0).verdict;
            let baseline = 24.0_f64.max(24.0 * then / now);
            assert_eq!(judged(24.0 * then / now + seconds), Verdict::Within);
            assert_eq!(judged(baseline + 2.0 * TICK_SECONDS), Verdict::Slower);
        }
    }

    #[test]
    fn the_marginal_cost_needs_a_finished_and_judged_10k_tally() {
        let (_keep, directory) = test_directory();
        if !child(
            "the_marginal_cost_needs_a_finished_and_judged_10k_tally",
            &directory,
            None,
        ) {
            return;
        }
        let steady = || vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        let samples = idle_samples(120, 0, 0);
        // No 10,000-ballot case ran: excused, and the case passes.
        let (messages, run, _) = run_cases(
            &directory,
            &samples,
            vec![(Profile::FullTally, Box::new(the_100k_tally), steady(), true)],
        );
        assert_eq!(messages, [""]);
        assert!(!verdicts(&run, "FullTally").contains_key(metrics::TALLY_MARGINAL));
        // The 10,000-ballot case started and did not finish: missing.
        let (messages, _, _) = run_cases(
            &directory,
            &samples,
            vec![
                (
                    Profile::ScalingTally,
                    Box::new(the_10k_tally),
                    vec![rates(9_500.0, 92_000.0)],
                    false,
                ),
                (Profile::FullTally, Box::new(the_100k_tally), steady(), true),
            ],
        );
        assert!(
            messages[1].contains("the 10,000-ballot case of this run did not finish"),
            "{messages:?}"
        );
        // It was unjudged: missing too.
        let noisy = vec![
            rates(9_500.0, 92_000.0),
            rates(8_000.0, 92_000.0),
            rates(8_000.0, 92_000.0),
        ];
        let (messages, _, _) = run_cases(
            &directory,
            &samples,
            vec![
                (Profile::ScalingTally, Box::new(the_10k_tally), noisy, true),
                (Profile::FullTally, Box::new(the_100k_tally), steady(), true),
            ],
        );
        assert!(messages[0].contains("too noisy"), "{messages:?}");
        assert!(
            messages[1].contains("gave no reference tally: its tally was not judged"),
            "{messages:?}"
        );
        // A judged one feeds it.
        let (messages, run, _) = run_cases(
            &directory,
            &samples,
            vec![
                (
                    Profile::ScalingTally,
                    Box::new(the_10k_tally),
                    steady(),
                    true,
                ),
                (Profile::FullTally, Box::new(the_100k_tally), steady(), true),
            ],
        );
        assert_eq!(messages, ["", ""], "{messages:?}");
        assert_eq!(
            verdicts(&run, "FullTally")[metrics::TALLY_MARGINAL],
            "no-baseline"
        );
        // Windmill is judged against its limit only.
        assert_eq!(
            verdicts(&run, "FullTally")["peak_memory_windmill"],
            "within"
        );
    }

    /// Review round 5: OOM kills were read for the full tally only, and a
    /// sampler that stopped left a partial window judged.
    #[test]
    fn every_case_fails_on_an_oom_kill_or_a_stopped_sampler() {
        let (_keep, directory) = test_directory();
        if !child(
            "every_case_fails_on_an_oom_kill_or_a_stopped_sampler",
            &directory,
            None,
        ) {
            return;
        }
        let steady = || vec![rates(9_500.0, 92_000.0), rates(9_450.0, 91_000.0)];
        // Killed from 10 s after now: within the case, which ends later.
        for (profile, fill) in [
            (
                Profile::CastLoad,
                Box::new(the_load) as Box<dyn Fn(&mut Case)>,
            ),
            (Profile::ScalingTally, Box::new(the_10k_tally)),
        ] {
            let (messages, _, history) = run_cases(
                &directory,
                &idle_samples(60, 1, 0),
                vec![(profile, fill, steady(), true)],
            );
            assert!(
                messages[0].contains("The kernel killed 1 process(es) of windmill"),
                "{profile:?} {messages:?}"
            );
            assert!(recorded_keys(&history).is_empty(), "{history}");
        }
        // The sampler wrote its last sample 20 s before the case ended.
        let (messages, _, _) = run_cases(
            &directory,
            &idle_samples(-20, 0, 0),
            vec![(Profile::CastLoad, Box::new(the_load), steady(), true)],
        );
        assert!(
            messages[0].contains("The memory sampler stopped"),
            "{messages:?}"
        );
        // No sampler at all.
        let (messages, _, _) = run_cases(
            &directory,
            "",
            vec![(
                Profile::ScalingTally,
                Box::new(the_10k_tally),
                steady(),
                true,
            )],
        );
        assert!(
            messages[0].contains("No memory sampler watched this case"),
            "{messages:?}"
        );
    }

    /// Review round 4: noisy values are reported, never judged.
    #[test]
    fn noisy_values_are_report_only() {
        for name in [
            metrics::CAST_P99,
            metrics::BALLOT_BOX_FILL,
            metrics::VOTER_IMPORT,
            metrics::TALLY_PER_BALLOT,
        ] {
            assert!(Profile::FullTally.reports_only(name), "{name}");
        }
        assert!(Profile::CastLoad.reports_only("ballot_box_bytes_per_ballot"));
        assert!(Profile::CastLoad.reports_only("electoral_log_bytes_per_ballot"));
        assert!(!Profile::FullTally.reports_only("ballot_box_bytes_per_ballot"));
        assert!(!Profile::FullTally.reports_only(metrics::TALLY));
        assert!(!Profile::CastLoad.reports_only(metrics::CAST_P50));
        let mut case = Case::start_at(Profile::CastLoad);
        case.record(Metric::storage("ballot_box_bytes_per_ballot"), 2_540.0);
        assert_eq!(case.values[0].0.rule, Rule::ReportOnly);
    }

    /// Review round 4: the 100,000-ballot tally's time per ballot could not
    /// fail: 1.3 times the 10,000 one's, fixed costs included, allowed a
    /// tally three times as slow. The marginal cost between the two can.
    #[test]
    fn the_tally_s_marginal_cost_fails_at_a_meaningful_slowdown() {
        let tally = |seconds: f64, ballots: i64| Tallied {
            seconds,
            ballots,
            calibration: 9_500.0,
        };
        // The measured OVCS runs (run guide, "Measured"): 56.4 s and 245 s, 53.3 s and 249 s.
        let (first, slack) = marginal(&tally(56.4, 10_000), &tally(245.0, 100_000)).unwrap();
        assert!((first - 2.0956).abs() < 1e-3, "{first}");
        // Two ticks and two of the driver's polls over 90,000 ballots.
        assert!((slack - 32.0 * 1000.0 / 90_000.0).abs() < 1e-9);
        let (second, _) = marginal(&tally(53.3, 10_000), &tally(249.0, 100_000)).unwrap();
        let (third, _) = marginal(&tally(55.0, 10_000), &tally(233.0, 100_000)).unwrap();
        let metric = Metric::capped_difference(metrics::TALLY_MARGINAL, Unit::Milliseconds, slack);
        let recorded: Vec<Recorded> = [first, second, third]
            .iter()
            .map(|value| Recorded {
                value: *value,
                calibration: Some(9_500.0),
            })
            .collect();
        let judge = |seconds: f64| {
            let (value, _) = marginal(&tally(53.3, 10_000), &tally(seconds, 100_000)).unwrap();
            benchmark::judge(&metric, value, Some(9_500.0), &recorded, 0.0).verdict
        };
        assert_eq!(judge(249.0), Verdict::Within);
        // A 100,000-ballot tally 30% slower than 249 s fails.
        assert_eq!(judge(249.0 * 1.3), Verdict::Slower);
        // The old rule allowed it: 3.24 ms per ballot against 1.3 x 5.33.
        let (old_value, old_limit) = (249.0 * 1.3 / 100.0, 1.3 * 53.3 / 10.0);
        assert!(std::hint::black_box(old_value) < std::hint::black_box(old_limit));
        // A slower runner during the smaller case is scaled first.
        let slower = Tallied {
            calibration: 4_750.0,
            ..tally(112.8, 10_000)
        };
        let (scaled, _) = marginal(&slower, &tally(245.0, 100_000)).unwrap();
        assert!((scaled - first).abs() < 1e-9);
        assert!(marginal(&tally(245.0, 100_000), &tally(56.4, 10_000)).is_none());
    }

    #[test]
    fn an_empty_cast_window_measures_nothing() {
        let empty = Outcome {
            casts_per_second: 0.0,
            cast_p50_ms: None,
            cast_p99_ms: None,
            login_p50_ms: None,
            counted: 0,
            accepted: 3,
            failures: Vec::new(),
            exhausted: false,
        };
        assert!(load_metrics(&empty).is_empty());
        let measured = Outcome {
            casts_per_second: 40.0,
            cast_p50_ms: Some(75.0),
            cast_p99_ms: Some(122.0),
            login_p50_ms: Some(96.0),
            counted: 2_400,
            ..empty
        };
        let names: Vec<String> = load_metrics(&measured)
            .into_iter()
            .map(|(metric, _)| metric.name)
            .collect();
        assert_eq!(
            names,
            [
                metrics::CASTS_PER_SECOND,
                metrics::CAST_P50,
                metrics::CAST_P99,
                metrics::LOGIN_P50
            ]
        );
    }

    #[test]
    fn ovcs_phases_run_from_the_first_mix_to_every_board_decrypted_and_the_results() {
        let execution = |at: &str, phases: &[&str], results: bool| {
            let boards: Vec<Json> = phases.iter().map(|phase| json!({"phase": phase})).collect();
            json!({
                "created_at": format!("2026-12-16T10:00:{at}+00:00"),
                "status": {"boards": boards},
                "results_event_id": if results { json!("r") } else { Json::Null },
            })
        };
        let executions = [
            execution("40", &["DECRYPTED", "DECRYPTED"], false),
            execution("00", &["BALLOTS_POSTED", "BALLOTS_POSTED"], false),
            execution("10", &["MIXING", "BALLOTS_POSTED"], false),
            execution("20", &["DECRYPTING", "MIXING"], false),
            execution("25", &["DECRYPTED", "DECRYPTING"], false),
            execution("45", &["DECRYPTED", "DECRYPTED"], true),
        ];
        assert_eq!(
            phases(&executions),
            Phases {
                mixing: Some(15.0),
                decryption: Some(15.0),
                results: Some(5.0),
            }
        );
        let metrics = phase_metrics(&phases(&executions), 1000);
        assert_eq!(metrics.len(), 3);
        assert_eq!(metrics[0].0.name, metrics::MIXING);
        assert!((metrics[0].1 - 15.0).abs() < 1e-9);
    }

    #[test]
    fn release_phases_follow_the_elections_status() {
        let execution = |at: &str, status: &str, results: bool| {
            json!({
                "created_at": format!("2026-12-16T10:01:{at}Z"),
                "status": {"elections_status": [{"status": status}]},
                "results_event_id": if results { json!("r") } else { Json::Null },
            })
        };
        let executions = [
            execution("00", "WAITING", false),
            execution("05", "MIXING", false),
            execution("30", "DECRYPTING", false),
            execution("50", "SUCCESS", true),
        ];
        assert_eq!(
            phases(&executions),
            Phases {
                mixing: Some(25.0),
                decryption: Some(20.0),
                // The execution that decrypted also names the results.
                results: None,
            }
        );
    }

    #[test]
    fn phases_never_seen_are_not_reported() {
        let only =
            [json!({"created_at": "2026-12-16T10:00:00Z", "status": {}, "results_event_id": "r"})];
        assert_eq!(phases(&only), Phases::default());
        assert!(phase_metrics(&Phases::default(), 10).is_empty());
        // Mixed and decrypted in one execution: decryption fell between two.
        let board = |phase: &str| json!({"boards": [{"phase": phase}]});
        let skipped = [
            json!({"created_at": "2026-12-16T10:00:00Z", "status": board("MIXING")}),
            json!({"created_at": "2026-12-16T10:01:00Z", "status": board("DECRYPTED")}),
        ];
        let seen = phases(&skipped);
        assert_eq!(seen.mixing, Some(60.0));
        assert_eq!(seen.decryption, None);
    }

    #[test]
    fn storage_grows_per_ballot() {
        let before = BTreeMap::from([("ballot_box_bytes_per_ballot", 1_000), ("x", 5)]);
        let after = BTreeMap::from([("ballot_box_bytes_per_ballot", 41_000)]);
        let metrics = storage_metrics(&before, &after, 10);
        assert_eq!(metrics.len(), 1);
        assert_eq!(metrics[0].1, 4_000.0);
        assert_eq!(metrics[0].0.unit, Unit::Bytes);
    }

    #[test]
    fn shapes_name_electorate_areas_and_load() {
        assert_eq!(shape(100_000, 10, None), "100000x10");
        let plan = super::super::cast_load::Plan {
            concurrency: 8,
            warm_up: Duration::from_secs(15),
            measured: Duration::from_secs(60),
        };
        assert_eq!(shape(6_000, 2, Some(&plan)), "6000x2-8voters-60s");
    }
}
