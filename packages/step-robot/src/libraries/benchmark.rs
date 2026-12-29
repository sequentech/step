// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Benchmarks: values a case measured, judged against the values runs of the
//! base branch recorded.
//!
//! A benchmark is keyed by product, shape and metric
//! (`ovcs/100000x10/tally_seconds`): runs of other keys are never compared. A
//! metric has a unit, a [`Direction`] and a [`Kind`]. A *normalised* metric
//! depends on the runner's speed and is scaled by a calibration: Ed25519
//! signatures per second on one core ([`Calibration::SingleCore`]) for work
//! that runs inside CPU-capped services, or on every core the driver sees
//! ([`Calibration::MultiCore`]) for work spread over uncapped services. A time
//! (lower is better) scales inversely with that rate, a rate (higher is better)
//! proportionally. An *absolute* metric (bytes, MiB) is compared as measured.
//!
//! A case calibrates on a quiet host: before its work, once the stack has
//! gone idle, and after it, once the stack has gone idle again (the run
//! script samples the services' CPU; see `benchmark_case`). A normalised value
//! is scaled once, by the mean of its own calibration's two rates, and its
//! *drift* is how far that rate moved between them. The mean is within half
//! the drift of either rate, so the value's tolerance is widened by half its
//! drift, the total never past the metric's largest tolerance. Beyond
//! [`MAX_DRIFT`] the runner's speed changed too much to judge by it: the case
//! calibrates once more, and when the drift is still beyond the bound the
//! value is `unjudged`, which fails its case on every run ("the runner is too
//! noisy to judge"), and nothing of the case is recorded. Only the
//! calibrations of the values the case judges count: a report-only value is
//! never unjudged, and its calibration's drift fails nothing (the value is
//! then not recorded). Absolute values are judged whatever the drift.
//!
//! [`judge`] compares a value with the median of the recorded values of its
//! key (the last [`KEPT_RUNS`]), after scaling them to this runner, by the
//! metric's [`Rule`]; a key with fewer than [`MIN_RECORDED`] values has no
//! baseline yet. The history file holds every key's recorded values; a run
//! writes `benchmarks/history.json` (the history it read plus its own values)
//! and `benchmarks/run.json` to the results directory.
//!
//! `benchmarks/run.json`, read by the Election Test Explorer:
//!
//! ```json
//! {
//!   "version": 1,
//!   "product": "ovcs | release-10.1",
//!   "commit": "<GITHUB_SHA, or empty>",
//!   "recorded_at": "<RFC 3339>",
//!   "runner": {"cpu": "<model name>", "cpus": 4},
//!   "calibration": {"before": 1.0, "after": 1.0, "multi_before": 1.0, "multi_after": 1.0},
//!   "drift": 0.03,
//!   "unjudged": false,
//!   "cases": [{
//!     "case": "<Robot test name>",
//!     "calibration": {"before": {"single": 1.0, "multi": 1.0}, "after": {"single": 1.0, "multi": 1.0}},
//!     "drift": {"single": 0.01, "multi": 0.03},
//!     "remeasured": false,
//!     "idle": {"before": {"waited_seconds": 4.0, "idle": true, "cores": 0.08},
//!              "after": {"waited_seconds": 31.0, "idle": true, "cores": 0.11}}
//!   }],
//!   "metrics": [{
//!     "key": "<product>/<shape>/<metric>",
//!     "case": "<Robot test name>",
//!     "metric": "tally_seconds",
//!     "unit": "s | B | MiB | ballots/s | ms",
//!     "direction": "lower | higher",
//!     "kind": "normalised | absolute",
//!     "value": 231.4,
//!     "verdict": "no-baseline | within | slower | worse | report-only | unjudged | missing",
//!     "allowed": 254.5,
//!     "tolerance": 0.1,
//!     "drift": null,
//!     "recorded": [230.1]
//!   }]
//! }
//! ```
//!
//! `calibration` holds the first case's rates before its work and the last
//! case's after it; `drift` is the largest drift of any case (of the
//! calibrations its normalised values use), and `unjudged` is true when any
//! case's values were unjudged. Each of `cases` holds a case's rates, the
//! drift of each, whether it calibrated after its work a second time, and how
//! long it waited for the stack to go idle before each calibration: `idle` is
//! false when the stack was still busy at the end of the wait (it calibrated
//! anyway) and null when no CPU samples said (`cores` is the sampled
//! services' CPU, in cores, at the end of the wait). A case that calibrated
//! again after its work also keeps the first of the two as `first_after`, in
//! `calibration` and `idle`; `after` is the one it was judged with. A metric's `allowed` and
//! `tolerance` are null when nothing bounds the value (`no-baseline`,
//! `report-only`, `unjudged`, `missing`); its `drift` is the widening its
//! tolerance got, or null; `recorded` holds the values the run was judged
//! against, in the metric's unit and scaled to this runner. `slower` fails a
//! lower-is-better metric, `worse` a higher-is-better one, `missing` a metric
//! the case requires and did not measure (its `value` is null).

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use serde_json::{json, Value as Json};

/// The version of `run.json` and `history.json`.
pub const VERSION: u64 = 1;
/// How many recorded values a key keeps.
pub const KEPT_RUNS: usize = 5;
/// How many recorded values a key needs before a value can fail against them.
pub const MIN_RECORDED: usize = 3;
/// The most a calibration may move during a case for its normalised values
/// to be judged at all (with their tolerance widened by half the drift). Both
/// calibrations are taken with the stack idle, so a larger move is the runner
/// itself changing speed: other work on it, or throttling.
pub const MAX_DRIFT: f64 = 0.10;
/// The least growth of a peak that fails a memory benchmark.
pub const MEMORY_TOLERANCE: f64 = 0.10;
/// The most the recorded peaks' spread widens [`MEMORY_TOLERANCE`] to.
pub const MEMORY_MAX_TOLERANCE: f64 = 0.25;
/// The least growth of a peak, in MiB, that fails a memory benchmark.
pub const MEMORY_SLACK_MIB: f64 = 64.0;
/// The share of a container's memory limit no peak may exceed.
pub const MEMORY_LIMIT_SHARE: f64 = 0.80;
/// Bytes in a MiB.
pub const MIB: f64 = 1024.0 * 1024.0;
/// The directory of the results that holds the benchmark files.
pub const DIRECTORY: &str = "benchmarks";
/// The run's metrics.
pub const RUN_FILE: &str = "run.json";
/// The recorded values with this run's.
pub const HISTORY_FILE: &str = "history.json";
/// The run's metrics as a Markdown table.
pub const SUMMARY_FILE: &str = "summary.md";
/// The start of a memory metric's name, before the service's.
pub const MEMORY_PREFIX: &str = "peak_memory_";
/// The memory samples the run script writes (see [`memory_peaks`]).
pub const MEMORY_FILE: &str = "memory.tsv";
/// How long each one-core calibration round signs for.
const ROUND_SECONDS: f64 = 1.0;
/// Calibration rounds; the fastest counts, since other work on the host only slows a round.
const ROUNDS: usize = 5;
/// How long each all-core calibration round signs for: five of the memory
/// sampler's one-second rounds, which every core signing stretches to 1.4 s
/// (a release 10.1 lane: 1.1 to 1.4 s apart during the calibrations). The
/// stack's level during a round is its CPU time interpolated at the round's
/// ends ([`cores_between`]), whose error is up to a sampler's round of the
/// stack's work at each end: a longer round dilutes it.
pub const MULTI_ROUND_SECONDS: f64 = 5.0;
/// All-core calibration rounds.
const MULTI_ROUNDS: usize = 3;

/// Which way is better.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Times, sizes, latencies.
    Lower,
    /// Throughput.
    Higher,
}

impl Direction {
    /// The `run.json` name.
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Lower => "lower",
            Direction::Higher => "higher",
        }
    }
}

/// Which runner speed a normalised metric is scaled by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Calibration {
    /// One core: work inside the CPU-capped services (Windmill, the trustees).
    SingleCore,
    /// Every core the driver sees: work spread over uncapped services.
    MultiCore,
}

/// Whether the runner's speed matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Scaled by a calibration.
    Normalised(Calibration),
    /// Compared as measured.
    Absolute,
}

impl Kind {
    /// The `run.json` name.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Normalised(_) => "normalised",
            Kind::Absolute => "absolute",
        }
    }
}

/// The unit of a metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// Seconds.
    Seconds,
    /// Milliseconds.
    Milliseconds,
    /// Bytes.
    Bytes,
    /// Mebibytes.
    Mebibytes,
    /// Accepted ballots per second.
    BallotsPerSecond,
}

impl Unit {
    /// The `run.json` name.
    pub fn as_str(self) -> &'static str {
        match self {
            Unit::Seconds => "s",
            Unit::Milliseconds => "ms",
            Unit::Bytes => "B",
            Unit::Mebibytes => "MiB",
            Unit::BallotsPerSecond => "ballots/s",
        }
    }
}

/// How a value is judged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rule {
    /// Against the recorded values: worse than their median by more than
    /// `tolerance` fails. The recorded values' own spread widens the tolerance,
    /// up to `max_tolerance`, so a noisy history cannot fail a run as good as
    /// the runs it holds, and one bad recorded run cannot hide a large change.
    /// The allowance is at least `slack` (in the metric's unit) beyond the
    /// median: the quantum of a time a periodic task advances (Windmill's beat,
    /// plus the driver's poll of the work's status). A quantum is wall time and
    /// does not scale with the runner, so it is added after scaling. With
    /// `wall_credit`, a normalised value's scaled median is also raised towards
    /// the median as recorded, by at most one `slack`: the ticks a run waits
    /// do not get shorter on a faster runner, so a run one tick later than its
    /// recorded runs does not fail on that alone where the runners differ by
    /// less than a tick's worth, and the credit never gives away more of the
    /// runners' difference than one more quantum. The credited allowance is
    /// never above the median as recorded plus one `slack`, so a value later
    /// than that passes only within the tolerance, as without the credit.
    Recorded {
        tolerance: f64,
        max_tolerance: f64,
        slack: f64,
        wall_credit: bool,
    },
    /// The memory peak of a service with a limit of `limit_mib`: more than
    /// [`MEMORY_LIMIT_SHARE`] of it fails, with or without history; with
    /// [`Footprint::Process`], so does more than the recorded median by
    /// [`MEMORY_TOLERANCE`] (widened by the recorded peaks' spread up to
    /// [`MEMORY_MAX_TOLERANCE`]) or [`MEMORY_SLACK_MIB`], whichever is more. A
    /// service without a limit is [`Rule::ReportOnly`]: its peak depends on the
    /// host's memory.
    Memory {
        limit_mib: f64,
        footprint: Footprint,
    },
    /// Reported, never judged.
    ReportOnly,
}

/// What a service's working set mostly holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Footprint {
    /// The process's own memory, which the work it does sets.
    Process,
    /// Memory that grows into what the service is let keep: a JVM's heap (up
    /// to its maximum, collected when it likes) or a database's caches (shared
    /// buffers and the page cache it keeps active). Judged against its limit
    /// only.
    Elastic,
}

/// What a benchmark measures.
#[derive(Clone, Debug, PartialEq)]
pub struct Metric {
    /// The metric's name, e.g. `tally_seconds`.
    pub name: String,
    pub unit: Unit,
    pub direction: Direction,
    pub kind: Kind,
    pub rule: Rule,
}

/// The default judgement of a time: 10%, widened by the history's spread to 20%.
pub const TIME_RULE: Rule = Rule::Recorded {
    tolerance: 0.10,
    max_tolerance: 0.20,
    slack: 0.0,
    wall_credit: false,
};
/// Casting under load: 15%, widened to 30%.
pub const LOAD_RULE: Rule = Rule::Recorded {
    tolerance: 0.15,
    max_tolerance: 0.30,
    slack: 0.0,
    wall_credit: false,
};
/// Storage: 2%, widened to 5%.
pub const STORAGE_RULE: Rule = Rule::Recorded {
    tolerance: 0.02,
    max_tolerance: 0.05,
    slack: 0.0,
    wall_credit: false,
};

impl Metric {
    /// A metric judged by `rule`.
    pub fn new(name: &str, unit: Unit, direction: Direction, kind: Kind, rule: Rule) -> Self {
        Self {
            name: name.to_string(),
            unit,
            direction,
            kind,
            rule,
        }
    }

    /// The same metric, reported and never judged.
    #[must_use]
    pub fn report_only(mut self) -> Self {
        self.rule = Rule::ReportOnly;
        self
    }

    /// A time of work in the capped services, judged by [`TIME_RULE`] with
    /// `tick` of slack: Windmill's beat advances that work once per tick, so
    /// the time moves by up to one tick with no change in the work (the caller
    /// adds the interval it polls the work's status at). The work waits for
    /// the beat's ticks, wall time a faster runner does not shorten: the
    /// recorded median is credited up to one tick ([`Rule::Recorded`]).
    pub fn capped_time(name: &str, unit: Unit, tick: f64) -> Self {
        Self::ticked(name, unit, tick, true)
    }

    /// The difference of two [`Metric::capped_time`] times (the tally's
    /// marginal cost), with `slack` for both their quanta: their ticks cancel
    /// out in the difference, so the recorded median earns no credit and the
    /// difference scales with the runner as the work does.
    pub fn capped_difference(name: &str, unit: Unit, slack: f64) -> Self {
        Self::ticked(name, unit, slack, false)
    }

    fn ticked(name: &str, unit: Unit, tick: f64, wall_credit: bool) -> Self {
        let rule = match TIME_RULE {
            Rule::Recorded {
                tolerance,
                max_tolerance,
                ..
            } => Rule::Recorded {
                tolerance,
                max_tolerance,
                slack: tick,
                wall_credit,
            },
            rule => rule,
        };
        Self::new(
            name,
            unit,
            Direction::Lower,
            Kind::Normalised(Calibration::SingleCore),
            rule,
        )
    }

    /// A time of work spread over the uncapped services, judged by [`TIME_RULE`].
    pub fn spread_time(name: &str, unit: Unit) -> Self {
        Self::new(
            name,
            unit,
            Direction::Lower,
            Kind::Normalised(Calibration::MultiCore),
            TIME_RULE,
        )
    }

    /// The same metric with `quantum` of slack (see [`Rule::Recorded`]): a
    /// time measured by polling at that interval.
    #[must_use]
    pub fn quantised(mut self, quantum: f64) -> Self {
        if let Rule::Recorded { slack, .. } = &mut self.rule {
            *slack = slack.max(quantum);
        }
        self
    }

    /// Bytes per ballot, judged by [`STORAGE_RULE`].
    pub fn storage(name: &str) -> Self {
        Self::new(
            name,
            Unit::Bytes,
            Direction::Lower,
            Kind::Absolute,
            STORAGE_RULE,
        )
    }

    /// A service's peak memory: report-only without a limit.
    pub fn memory(service: &str, limit_mib: Option<f64>, footprint: Footprint) -> Self {
        Self::new(
            &memory_metric(service),
            Unit::Mebibytes,
            Direction::Lower,
            Kind::Absolute,
            limit_mib.map_or(Rule::ReportOnly, |limit_mib| Rule::Memory {
                limit_mib,
                footprint,
            }),
        )
    }
}

/// The name of a service's peak memory metric.
pub fn memory_metric(service: &str) -> String {
    format!("{MEMORY_PREFIX}{}", service.replace('-', "_"))
}

/// The verdict on one value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Fewer than [`MIN_RECORDED`] recorded values of this key yet.
    NoBaseline,
    /// Within what the rule allows.
    Within,
    /// A lower-is-better value above what the rule allows.
    Slower,
    /// A higher-is-better value below what the rule allows.
    Worse,
    /// Reported, not judged.
    ReportOnly,
    /// A normalised value measured while its calibration moved by more than
    /// [`MAX_DRIFT`], twice: neither judged nor recorded, and failing its
    /// case (the runner is too noisy to judge).
    Unjudged,
    /// Required by the case and not measured.
    Missing,
}

impl Verdict {
    /// The `run.json` name.
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::NoBaseline => "no-baseline",
            Verdict::Within => "within",
            Verdict::Slower => "slower",
            Verdict::Worse => "worse",
            Verdict::ReportOnly => "report-only",
            Verdict::Unjudged => "unjudged",
            Verdict::Missing => "missing",
        }
    }

    /// Whether the verdict fails the case.
    pub fn fails(self) -> bool {
        matches!(
            self,
            Verdict::Slower | Verdict::Worse | Verdict::Missing | Verdict::Unjudged
        )
    }

    /// Whether the value may join the recorded history: only a value that
    /// passed. A slower or worse value never does, so the baseline never moves
    /// towards a regression: it stays red on every later run until the history
    /// is reset deliberately (see "Benchmarks" in the battery's run guide).
    pub fn records(self) -> bool {
        !self.fails()
    }
}

/// A value of the history: what was measured and the calibration it was measured with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recorded {
    pub value: f64,
    /// The rate of the metric's calibration; `None` for absolute metrics.
    pub calibration: Option<f64>,
}

/// A judged value.
#[derive(Clone, Debug, PartialEq)]
pub struct Judgement {
    pub verdict: Verdict,
    /// The bound the value was held to.
    pub allowed: Option<f64>,
    /// The share of the median the bound allows.
    pub tolerance: Option<f64>,
    /// How much the drift of the value's calibration widened the tolerance
    /// (half the drift, less what the metric's largest tolerance cut off).
    pub drift: Option<f64>,
    /// The recorded values, scaled to this runner.
    pub recorded: Vec<f64>,
}

/// Both calibrations: Ed25519 signatures per second on one core and on all.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rates {
    pub single: f64,
    pub multi: f64,
}

/// One all-core calibration round: when it signed (ms since the epoch) and
/// its rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    pub start_ms: u64,
    pub end_ms: u64,
    pub rate: f64,
}

impl Rates {
    /// Measures both rates.
    pub fn measure() -> Self {
        Self::measure_rounds().0
    }

    /// Measures both rates, with each all-core round: the all-core rate is
    /// the fastest round's.
    pub fn measure_rounds() -> (Self, Vec<Round>) {
        let single = single_core();
        let rounds = multi_core_rounds();
        let multi = rounds.iter().map(|round| round.rate).fold(0.0, f64::max);
        (Self { single, multi }, rounds)
    }

    /// The rate `calibration` names.
    pub fn of(&self, calibration: Calibration) -> f64 {
        match calibration {
            Calibration::SingleCore => self.single,
            Calibration::MultiCore => self.multi,
        }
    }

    /// How far the rate `calibration` names moved by `after`.
    pub fn drift(&self, after: &Self, calibration: Calibration) -> f64 {
        drift(self.of(calibration), after.of(calibration))
    }
}

/// How far `after` moved from `before`, as a share of `before`.
pub fn drift(before: f64, after: f64) -> f64 {
    if before > 0.0 {
        (after - before).abs() / before
    } else {
        f64::INFINITY
    }
}

/// Signatures per second while `threads` threads sign: the fastest of [`ROUNDS`] rounds.
fn signing_rate(threads: usize) -> f64 {
    signing_rounds(threads, ROUNDS, ROUND_SECONDS)
        .iter()
        .map(|round| round.rate)
        .fold(0.0, f64::max)
}

/// `rounds` rounds of `threads` threads signing for `seconds` each.
fn signing_rounds(threads: usize, rounds: usize, seconds: f64) -> Vec<Round> {
    let epoch_ms = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            })
    };
    (0..rounds)
        .map(|_| {
            let start_ms = epoch_ms();
            let start = Instant::now();
            let signed: u64 = std::thread::scope(|scope| {
                let workers: Vec<_> = (0..threads)
                    .map(|thread| scope.spawn(move || sign_for(thread, seconds)))
                    .collect();
                workers
                    .into_iter()
                    .map(|worker| worker.join().unwrap_or(0))
                    .sum()
            });
            Round {
                start_ms,
                end_ms: epoch_ms(),
                rate: signed as f64 / start.elapsed().as_secs_f64(),
            }
        })
        .collect()
}

/// Signs for `seconds`; how many signatures.
fn sign_for(thread: usize, seconds: f64) -> u64 {
    let seed = [u8::try_from(thread % 256).unwrap_or(0); 32];
    let Ok(pair) = ring::signature::Ed25519KeyPair::from_seed_unchecked(&seed) else {
        return 0;
    };
    let start = Instant::now();
    let mut signed = 0u64;
    let mut message = [0u8; 64];
    while start.elapsed().as_secs_f64() < seconds {
        for _ in 0..64 {
            let signature = pair.sign(&message);
            message[..8].copy_from_slice(&signature.as_ref()[..8]);
        }
        signed += 64;
    }
    signed
}

/// Ed25519 signatures per second on one core.
pub fn single_core() -> f64 {
    signing_rate(1)
}

/// Ed25519 signatures per second on every core this process may use, in
/// each of [`MULTI_ROUNDS`] rounds of [`MULTI_ROUND_SECONDS`].
pub fn multi_core_rounds() -> Vec<Round> {
    signing_rounds(
        std::thread::available_parallelism().map_or(1, std::num::NonZero::get),
        MULTI_ROUNDS,
        MULTI_ROUND_SECONDS,
    )
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.is_empty() {
        0.0
    } else if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    }
}

/// The spread of sorted positive `values`: the largest over the smallest, less one.
fn spread(sorted: &[f64]) -> f64 {
    match (sorted.first(), sorted.last()) {
        (Some(low), Some(high)) if *low > 0.0 => high / low - 1.0,
        _ => 0.0,
    }
}

/// `recorded` scaled to a runner whose calibration is `calibration`: a time
/// scales inversely with the runner's rate, a rate proportionally.
pub fn scaled(metric: &Metric, recorded: &Recorded, calibration: Option<f64>) -> f64 {
    match (metric.kind, recorded.calibration, calibration) {
        (Kind::Normalised(_), Some(then), Some(now)) if then > 0.0 && now > 0.0 => {
            match metric.direction {
                Direction::Lower => recorded.value * then / now,
                Direction::Higher => recorded.value * now / then,
            }
        }
        _ => recorded.value,
    }
}

/// Judges `value`, measured with `calibration` (the mean before and after the
/// case of the metric's own calibration rate, taken on a quiet host) while
/// that rate drifted by `drift` (see [`Rates::drift`]), against the
/// `recorded` values of its key.
///
/// A normalised value is scaled once, by `calibration`, and its tolerance
/// widened by half the drift (the mean is that close to either rate), the
/// total no more than the rule's `max_tolerance`. Beyond [`MAX_DRIFT`] a
/// judged value is `unjudged`; a report-only value stays `report-only`.
pub fn judge(
    metric: &Metric,
    value: f64,
    calibration: Option<f64>,
    recorded: &[Recorded],
    drift: f64,
) -> Judgement {
    let mut scaled_values: Vec<f64> = recorded
        .iter()
        .map(|entry| scaled(metric, entry, calibration))
        .collect();
    let shown = scaled_values.clone();
    let normalised = matches!(metric.kind, Kind::Normalised(_));
    // NaN (no calibration) is as far as a drift goes.
    let drift = if drift.is_nan() { f64::INFINITY } else { drift };
    let judged =
        |verdict, allowed: Option<f64>, tolerance: Option<f64>, widened: Option<f64>| Judgement {
            verdict,
            allowed,
            tolerance,
            drift: widened.filter(|widened| allowed.is_some() && *widened > 0.0),
            recorded: shown.clone(),
        };
    let beyond = |allowed: f64| match metric.direction {
        Direction::Lower if value > allowed => Verdict::Slower,
        Direction::Higher if value < allowed => Verdict::Worse,
        _ => Verdict::Within,
    };
    // A report-only value is never judged, so its calibration's drift
    // cannot leave it unjudged (nor fail its case).
    if metric.rule == Rule::ReportOnly {
        return judged(Verdict::ReportOnly, None, None, None);
    }
    if normalised && drift > MAX_DRIFT {
        return judged(Verdict::Unjudged, None, None, None);
    }
    match metric.rule {
        Rule::ReportOnly => judged(Verdict::ReportOnly, None, None, None),
        Rule::Recorded {
            tolerance,
            max_tolerance,
            slack,
            wall_credit,
        } => {
            if scaled_values.len() < MIN_RECORDED {
                return judged(Verdict::NoBaseline, None, None, None);
            }
            let typical = median(&mut scaled_values);
            let steady = tolerance.max(spread(&scaled_values).min(max_tolerance));
            let widening = if normalised { drift / 2.0 } else { 0.0 };
            let tolerance = (steady + widening).min(max_tolerance.max(steady));
            let widened = tolerance - steady;
            // A quantised time: its quantum is added after scaling, to the scaled median
            // raised towards the median as recorded (a run on a faster runner does not get
            // through the beat's ticks any sooner, but its work is faster: the whole
            // difference of the runners would let a slower work through). The credit is at
            // most one quantum, so the allowance is never above the larger of the tolerance
            // and the scaled median plus two quanta. (Round 10 also capped it at the
            // tolerance's share of the scaled median, which bound only the times under
            // slack / tolerance, the ticks' own, and failed them one tick late on a runner
            // 18% faster.) The credit is at most the median as recorded less the scaled
            // median, so the credited allowance is never above the median as recorded plus
            // one quantum: a value later than that (a fixed overhead the work gained) passes
            // only within the tolerance of the scaled median, as it would without the credit.
            // Granting the credit only to a value within one quantum of the median as recorded
            // would change no verdict.
            let quantised_from = if normalised && wall_credit && slack > 0.0 {
                let mut values: Vec<f64> = recorded.iter().map(|entry| entry.value).collect();
                let credit = (median(&mut values) - typical).max(0.0);
                typical + credit.min(slack)
            } else {
                typical
            };
            let allowed = match metric.direction {
                Direction::Lower => (typical * (1.0 + tolerance)).max(quantised_from + slack),
                Direction::Higher => (typical * (1.0 - tolerance)).min(typical - slack),
            };
            let tolerance = if typical > 0.0 {
                (allowed / typical - 1.0).abs()
            } else {
                tolerance
            };
            judged(
                beyond(allowed),
                Some(allowed),
                Some(tolerance),
                Some(widened),
            )
        }
        Rule::Memory {
            limit_mib,
            footprint,
        } => {
            let ceiling = limit_mib * MEMORY_LIMIT_SHARE;
            let history = (footprint == Footprint::Process && scaled_values.len() >= MIN_RECORDED)
                .then(|| {
                    let typical = median(&mut scaled_values);
                    let tolerance =
                        MEMORY_TOLERANCE.max(spread(&scaled_values).min(MEMORY_MAX_TOLERANCE));
                    (
                        typical,
                        (typical * (1.0 + tolerance)).max(typical + MEMORY_SLACK_MIB),
                    )
                });
            let allowed = history.map_or(ceiling, |(_, allowed)| allowed.min(ceiling));
            let tolerance = history
                .filter(|(typical, _)| *typical > 0.0)
                .map(|(typical, _)| allowed / typical - 1.0);
            let verdict = match (beyond(allowed), history, footprint) {
                (Verdict::Within, None, Footprint::Process) => Verdict::NoBaseline,
                (verdict, _, _) => verdict,
            };
            judged(verdict, Some(allowed), tolerance, None)
        }
    }
}

/// The key of a metric of a product's benchmark shape.
pub fn key(product: &str, shape: &str, metric: &str) -> String {
    format!("{product}/{shape}/{metric}")
}

/// An empty history.
pub fn empty_history() -> Json {
    json!({"version": VERSION, "entries": []})
}

/// The recorded values of `key` in a history document
/// (`{"version": 1, "entries": [{"key", "value", "calibration", "commit", "recorded_at"}]}`).
pub fn recorded(history: &Json, key: &str) -> Vec<Recorded> {
    recorded_where(history, key, |_| true)
}

/// The field an entry of an all-core value carries when its calibration is
/// the all-core rate on the cores the stack left free (see
/// `benchmark_case::free_rates`), with [`STACK_CORRECTION`]: an entry
/// without it was calibrated beside whatever the idle stack used, or
/// corrected another way, and is not compared with one that was not.
pub const STACK_CORRECTED: &str = "stack_corrected";
/// How the all-core rate was corrected: each all-core round by the stack's
/// level during that round, the best corrected round counting. (Review round
/// 8's `true` corrected the fastest round by the level over the whole
/// calibration.)
pub const STACK_CORRECTION: &str = "per_round";

/// [`recorded`], of the entries `keep` accepts.
pub fn recorded_where(history: &Json, key: &str, keep: impl Fn(&Json) -> bool) -> Vec<Recorded> {
    history["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["key"] == key && keep(entry))
        .filter_map(|entry| {
            Some(Recorded {
                value: entry["value"].as_f64().filter(|value| value.is_finite())?,
                calibration: entry["calibration"].as_f64().filter(|rate| *rate > 0.0),
            })
        })
        .collect()
}

/// `history` without the entries of `keys`, and how many it dropped: a new
/// level of those keys accepted deliberately (`STEP_ROBOT_BENCHMARK_ACCEPT`),
/// which the run then records a first value of. With `before` (when the
/// accepting run was created) only the entries recorded before it are
/// dropped: a re-run of the accepting run, days later, keeps the values
/// recorded since at the new level. An entry without a readable
/// `recorded_at` is an old one, and is dropped.
pub fn without_keys(
    history: &Json,
    keys: &[String],
    before: Option<chrono::DateTime<chrono::FixedOffset>>,
) -> (Json, usize) {
    let mut kept = history.clone();
    let mut dropped = 0;
    let since = |entry: &Json| {
        before.is_some_and(|before| {
            entry["recorded_at"]
                .as_str()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| at >= before)
        })
    };
    if let Some(entries) = kept["entries"].as_array_mut() {
        let count = entries.len();
        entries.retain(|entry| {
            since(entry)
                || !keys
                    .iter()
                    .any(|key| entry["key"].as_str() == Some(key.as_str()))
        });
        dropped = count - entries.len();
    }
    (kept, dropped)
}

/// `history` with `entries` appended, keeping the last [`KEPT_RUNS`] of each
/// key. An entry of a commit the history already holds a value of the same
/// key from is left out: a re-run of a recording run (a push's second attempt)
/// must not count one commit twice.
pub fn with_entries(history: &Json, entries: &[Json]) -> Json {
    let mut all: Vec<Json> = history["entries"].as_array().cloned().unwrap_or_default();
    let recorded = |entry: &Json| {
        let commit = entry["commit"].as_str().unwrap_or_default();
        !commit.is_empty()
            && all
                .iter()
                .any(|known| known["key"] == entry["key"] && known["commit"] == commit)
    };
    let new: Vec<Json> = entries
        .iter()
        .filter(|entry| !recorded(entry))
        .cloned()
        .collect();
    all.extend(new);
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for entry in &all {
        *counts.entry(entry["key"].to_string()).or_default() += 1;
    }
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    all.retain(|entry| {
        let key = entry["key"].to_string();
        let excess = counts[&key].saturating_sub(KEPT_RUNS);
        let skip = skipped.entry(key).or_default();
        if *skip < excess {
            *skip += 1;
            false
        } else {
            true
        }
    });
    json!({"version": VERSION, "entries": all})
}

/// The problems of a history document: its version, and each entry's key,
/// value and calibration. A history with any is not judged against: a run
/// fails rather than compare with values it cannot trust.
pub fn history_problems(history: &Json) -> Vec<String> {
    let mut problems = Vec::new();
    if history["version"].as_u64() != Some(VERSION) {
        problems.push(format!(
            "its version is {}, not {VERSION}",
            history["version"]
        ));
    }
    let Some(entries) = history["entries"].as_array() else {
        problems.push("it has no list of entries".into());
        return problems;
    };
    for (index, entry) in entries.iter().enumerate() {
        let bad = |what: &str| format!("entry {index} {what}");
        let keyed = entry["key"]
            .as_str()
            .is_some_and(|key| key.split('/').count() == 3);
        if !keyed {
            problems.push(bad("has no product/shape/metric key"));
        }
        if !entry["value"].as_f64().is_some_and(f64::is_finite) {
            problems.push(bad("has no finite value"));
        }
        if !(entry["calibration"].is_null()
            || entry["calibration"].as_f64().is_some_and(|rate| rate > 0.0))
        {
            problems.push(bad(
                "has a calibration that is neither null nor a positive rate",
            ));
        }
    }
    problems
}

/// The history document at `path`; an empty history when no path is named.
///
/// # Errors
/// When the path names no file, or a file that is not a valid history
/// document (see [`history_problems`]): it fails closed, and is replaced
/// deliberately (see "Benchmarks" in the battery's run guide), never by a
/// run's own values. A run with no history yet names none.
pub fn read_history(path: Option<&Path>) -> anyhow::Result<Json> {
    let Some(path) = path else {
        return Ok(empty_history());
    };
    if !path.is_file() {
        anyhow::bail!(
            "{} names no file: a run without a recorded history leaves {} unset",
            path.display(),
            "STEP_ROBOT_BENCHMARK_HISTORY"
        );
    }
    let history: Json = serde_json::from_str(&std::fs::read_to_string(path)?)
        .map_err(|error| anyhow::anyhow!("{} is not JSON: {error}", path.display()))?;
    let problems = history_problems(&history);
    if !problems.is_empty() {
        anyhow::bail!(
            "{} is not a benchmark history: {}",
            path.display(),
            problems.join("; ")
        );
    }
    Ok(history)
}

/// What the runner is: its CPU model and the CPUs this process may use.
pub fn runner() -> Json {
    let model = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|info| {
            info.lines()
                .find(|line| line.starts_with("model name"))
                .and_then(|line| line.split_once(':'))
                .map(|(_, model)| model.trim().to_string())
        })
        .unwrap_or_default();
    let cpus = std::thread::available_parallelism().map_or(0, std::num::NonZero::get);
    json!({"cpu": model, "cpus": cpus})
}

/// One `run.json` metric.
pub fn metric_entry(
    key: &str,
    case: &str,
    metric: &Metric,
    value: f64,
    judgement: &Judgement,
) -> Json {
    json!({
        "key": key,
        "case": case,
        "metric": metric.name,
        "unit": metric.unit.as_str(),
        "direction": metric.direction.as_str(),
        "kind": metric.kind.as_str(),
        "value": round(value),
        "verdict": judgement.verdict.as_str(),
        "allowed": judgement.allowed.map(round),
        "tolerance": judgement.tolerance.map(round),
        "drift": judgement.drift.map(round),
        "recorded": judgement.recorded.iter().copied().map(round).collect::<Vec<_>>(),
    })
}

/// The `run.json` entry of a metric a case requires and did not measure.
pub fn missing_entry(key: &str, case: &str, metric: &Metric, reason: &str) -> Json {
    json!({
        "key": key,
        "case": case,
        "metric": metric.name,
        "unit": metric.unit.as_str(),
        "direction": metric.direction.as_str(),
        "kind": metric.kind.as_str(),
        "value": null,
        "verdict": Verdict::Missing.as_str(),
        "allowed": null,
        "tolerance": null,
        "drift": null,
        "recorded": [],
        "reason": reason,
    })
}

/// A drift for the files: four decimals, or null when it cannot be measured.
pub fn round_drift(drift: f64) -> Option<f64> {
    drift.is_finite().then(|| (drift * 1e4).round() / 1e4)
}

/// Six significant decimals are plenty and keep the files readable.
fn round(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

/// `run.json`'s metrics as a Markdown table: metric, value, allowed and verdict.
pub fn summary(run: &Json) -> String {
    let number = |value: &Json| match value.as_f64() {
        Some(value) if value.abs() >= 100.0 => format!("{value:.0}"),
        Some(value) if value.abs() >= 1.0 => format!("{value:.2}"),
        Some(value) => format!("{value:.4}"),
        None => "–".to_string(),
    };
    let all: Vec<&Json> = run["metrics"].as_array().into_iter().flatten().collect();
    let has = |verdict: Verdict| {
        all.iter()
            .any(|metric| metric["verdict"] == verdict.as_str())
    };
    let mut text = String::new();
    if run["history"] == json!(false) {
        text.push_str(
            "**No history: nothing judged.** No recorded runs were read (`STEP_ROBOT_BENCHMARK_HISTORY` named none: on CI the benchmarks' cache expired or was evicted, or no push recorded one yet), so every value is `no-baseline` and none can fail against a baseline; only the memory limits, missing values, OOM kills and the checks of the runner and the stack judge this run.\n\n",
        );
    }
    if run["unjudged"] == json!(true) || has(Verdict::Unjudged) {
        text.push_str(&format!(
            "**Runner too noisy to judge:** a case's calibration moved by more than {:.0}% between its calibrations on the idle stack, and again when measured once more, so its normalised values were neither judged nor recorded (`unjudged` below) and the case failed. Run it again on a quieter runner.\n\n",
            MAX_DRIFT * 100.0
        ));
    }
    let warned = |case: &Json| {
        case["warnings"]
            .as_array()
            .is_some_and(|warnings| !warnings.is_empty())
    };
    let busy = run["cases"].as_array().into_iter().flatten().any(|case| {
        !warned(case)
            && ["before", "first_after", "after"]
                .iter()
                .any(|when| case["idle"][when]["idle"] == json!(false))
    });
    let warnings: Vec<String> = run["cases"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|case| {
            let name = case["case"].as_str().unwrap_or_default().to_string();
            case["warnings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_str)
                .map(move |warning| format!("- {name}: {warning}\n"))
                .collect::<Vec<_>>()
        })
        .collect();
    let errors: Vec<String> = run["cases"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|case| {
            let name = case["case"].as_str().unwrap_or_default().to_string();
            case["errors"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_str)
                .map(move |error| format!("- {name}: {error}\n"))
                .collect::<Vec<_>>()
        })
        .collect();
    if !errors.is_empty() {
        text.push_str("**Nothing judged (failed):** a busy calibration's drift left a case none of its normalised values to judge; a case judged on nothing fails, in warn mode too.\n\n");
        text.push_str(&errors.concat());
        text.push('\n');
    }
    if !warnings.is_empty() {
        text.push_str("**Warned, not failed (`STEP_ROBOT_BENCHMARK_BUSY=warn`, a pull request's run):** a calibration found the stack busy. The case was judged on its values as measured and recorded nothing; on a push the same calibration fails the case.\n\n");
        text.push_str(&warnings.concat());
        text.push('\n');
    }
    if busy {
        text.push_str("**Stack not idle:** a case calibrated the runner on a stack still busy after the wait (below), which fails it: a busy stack's calibration does not measure the runner, and a stack that stays busy is a regression of its own.\n\n");
    }
    if has(Verdict::Missing) {
        text.push_str(
            "**Missing:** a case did not measure a value it requires (`missing` below).\n\n",
        );
    }
    text.push_str("| Benchmark | Value | Allowed | Verdict |\n| --- | ---: | ---: | --- |\n");
    for metric in &all {
        let unit = metric["unit"].as_str().unwrap_or_default();
        let verdict = metric["verdict"].as_str().unwrap_or_default();
        let failing = [
            Verdict::Slower,
            Verdict::Worse,
            Verdict::Missing,
            Verdict::Unjudged,
        ]
        .iter()
        .any(|known| known.as_str() == verdict);
        let mut marked = if failing {
            format!("**{verdict}**")
        } else {
            verdict.to_string()
        };
        if let Some(drift) = metric["drift"].as_f64() {
            marked.push_str(&format!(
                " (tolerance widened by {:.1} points for the runner's drift)",
                drift * 100.0
            ));
        }
        if let Some(reason) = metric["reason"].as_str() {
            marked.push_str(&format!(": {reason}"));
        }
        let allowed = if metric["allowed"].is_null() {
            "–".to_string()
        } else {
            format!("{} {unit}", number(&metric["allowed"]))
        };
        let value = if metric["value"].is_null() {
            "–".to_string()
        } else {
            format!("{} {unit}", number(&metric["value"]))
        };
        text.push_str(&format!(
            "| `{}` | {value} | {allowed} | {marked} |\n",
            metric["key"].as_str().unwrap_or_default(),
        ));
    }
    let cases: Vec<&Json> = run["cases"].as_array().into_iter().flatten().collect();
    if !cases.is_empty() {
        let percent = |value: &Json| {
            value
                .as_f64()
                .map_or("–".to_string(), |value| format!("{:.1}%", value * 100.0))
        };
        let wait = |idle: &Json| {
            let seconds = idle["waited_seconds"].as_f64().unwrap_or_default();
            let cores = idle["cores"]
                .as_f64()
                .map_or(String::new(), |cores| format!(", {cores:.2} cores"));
            let bound = idle["threshold"]
                .as_f64()
                .map_or(String::new(), |bound| format!(" of {bound:.2}"));
            match idle["idle"].as_bool() {
                Some(true) => format!("{seconds:.0} s{cores}{bound}"),
                Some(false) => {
                    let busiest: Vec<String> = idle["busiest"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|busy| {
                            format!(
                                "{} {}",
                                busy["service"].as_str().unwrap_or_default(),
                                busy["cores"]
                                    .as_f64()
                                    .map_or("restarted".to_string(), |cores| format!("{cores:.2}"))
                            )
                        })
                        .collect();
                    format!(
                        "**{seconds:.0} s, still busy{cores}{bound}: {}**",
                        busiest.join(", ")
                    )
                }
                None => "**not sampled**".to_string(),
            }
        };
        text.push_str(
            "\n| Case | Wait for the idle stack, before | after | Drift, one core | all cores |\n| --- | ---: | ---: | ---: | ---: |\n",
        );
        for case in cases {
            let remeasured = if case["remeasured"] == json!(true) {
                " (calibrated again)"
            } else {
                ""
            };
            text.push_str(&format!(
                "| {}{remeasured} | {} | {} | {} | {} |\n",
                case["case"].as_str().unwrap_or_default(),
                wait(&case["idle"]["before"]),
                wait(&case["idle"]["after"]),
                percent(&case["drift"]["single"]),
                percent(&case["drift"]["multi"]),
            ));
        }
    }
    if has(Verdict::NoBaseline) {
        text.push_str(&format!(
            "\nA value has no baseline until its key has {MIN_RECORDED} recorded values.\n"
        ));
    }
    let unlimited = all.iter().any(|metric| {
        metric["metric"]
            .as_str()
            .is_some_and(|name| name.starts_with(MEMORY_PREFIX))
            && metric["verdict"] == json!(Verdict::ReportOnly.as_str())
    });
    if unlimited {
        text.push_str(
            "\nA service without a memory limit in the benchmark overlay has its peak reported only: it depends on the host's memory.\n",
        );
    }
    text
}

/// One service's memory over a window of the samples.
#[derive(Clone, Debug, PartialEq)]
pub struct MemoryPeak {
    /// The largest working set sampled, in bytes.
    pub peak: u64,
    /// The container's memory limit, in bytes; `None` without one.
    pub limit: Option<u64>,
    /// Processes the kernel killed for memory during the window.
    pub oom_kills: u64,
}

/// One sample line of a service:
/// `<unix ms>\t<service>\t<working set bytes>\t<limit bytes, 0 for none>\t<OOM kills so far>\t<CPU microseconds so far, - when unknown>`
/// (older samplers wrote no CPU column).
#[derive(Clone, Debug, PartialEq)]
struct Sample<'a> {
    at: u64,
    service: &'a str,
    bytes: u64,
    limit: u64,
    kills: u64,
    cpu_us: Option<u64>,
}

fn samples(text: &str) -> impl Iterator<Item = Sample<'_>> {
    text.lines().filter_map(|line| {
        let fields: Vec<&str> = line.split('\t').collect();
        let (at, service, bytes, limit, kills, cpu) = match fields[..] {
            [at, service, bytes, limit, kills] => (at, service, bytes, limit, kills, None),
            [at, service, bytes, limit, kills, cpu] => {
                (at, service, bytes, limit, kills, Some(cpu))
            }
            _ => return None,
        };
        Some(Sample {
            at: at.parse().ok()?,
            service,
            bytes: bytes.parse().ok()?,
            limit: limit.parse().ok()?,
            kills: kills.parse().ok()?,
            cpu_us: cpu.and_then(|cpu| cpu.parse().ok()),
        })
    })
}

/// Each service's memory between `start_ms` and `end_ms` (Unix milliseconds)
/// in the samples the run script writes, one line per service and sample (see
/// [`Sample`]). The working set is the cgroup's `memory.current` less its
/// inactive file cache, as `docker stats` shows it. OOM kills count from the
/// last sample before the window.
pub fn memory_peaks(
    samples_text: &str,
    start_ms: u64,
    end_ms: u64,
) -> BTreeMap<String, MemoryPeak> {
    let mut peaks: BTreeMap<String, MemoryPeak> = BTreeMap::new();
    let mut before: BTreeMap<String, u64> = BTreeMap::new();
    for sample in samples(samples_text) {
        if sample.at < start_ms {
            before.insert(sample.service.to_string(), sample.kills);
            continue;
        }
        if sample.at > end_ms {
            continue;
        }
        let base = before.get(sample.service).copied().unwrap_or(0);
        let peak = peaks
            .entry(sample.service.to_string())
            .or_insert(MemoryPeak {
                peak: 0,
                limit: None,
                oom_kills: 0,
            });
        peak.peak = peak.peak.max(sample.bytes);
        peak.limit = (sample.limit > 0).then_some(sample.limit);
        peak.oom_kills = peak.oom_kills.max(sample.kills.saturating_sub(base));
    }
    peaks
}

/// The time of the last sample, in Unix milliseconds.
pub fn last_sample_ms(samples_text: &str) -> Option<u64> {
    samples(samples_text).map(|sample| sample.at).max()
}

/// How many of the sampler's rounds began at or after `at_ms`: the distinct
/// times of its samples from then. The sampler appends a round's services
/// one by one under the round's time, so the first such round is whole only
/// once a later one began.
pub fn rounds_from(samples_text: &str, at_ms: u64) -> usize {
    samples(samples_text)
        .map(|sample| sample.at)
        .chain(cpu_samples(samples_text).map(|(at, _, _)| at))
        .filter(|at| *at >= at_ms)
        .collect::<std::collections::BTreeSet<u64>>()
        .len()
}

/// The sampler's interval in seconds, from its `#\tinterval\t<seconds>` line;
/// one second when it names none.
pub fn sample_interval(samples_text: &str) -> f64 {
    samples_text
        .lines()
        .find_map(|line| {
            line.strip_prefix("#\tinterval\t")?
                .trim()
                .parse::<f64>()
                .ok()
        })
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .unwrap_or(1.0)
}

/// Every sample of a service's CPU time: `(unix ms, service, CPU microseconds so far)`.
/// A memory line carries it in its sixth column; a service the sampler
/// watches for its CPU alone (every other container of the stack) writes
/// `<unix ms>\t<service>\tcpu\t<CPU microseconds so far, - when unknown>`.
fn cpu_samples(text: &str) -> impl Iterator<Item = (u64, &str, u64)> {
    text.lines().filter_map(|line| {
        let fields: Vec<&str> = line.split('\t').collect();
        let (at, service, cpu) = match fields[..] {
            [at, service, "cpu", cpu] => (at, service, cpu),
            [at, service, bytes, _, _, cpu] if bytes.parse::<u64>().is_ok() => (at, service, cpu),
            _ => return None,
        };
        Some((at.parse().ok()?, service, cpu.parse().ok()?))
    })
}

/// Whether any sample says how much CPU its service used.
pub fn has_cpu_samples(samples_text: &str) -> bool {
    cpu_samples(samples_text).next().is_some()
}

/// The sampler's spacing between rounds, in seconds: its declared interval
/// ([`sample_interval`]), or the median time between its rounds when that is
/// longer. A round of `docker stats` (the fallback without cgroup files)
/// takes a second or more per container, so the declared interval alone
/// would read a working sampler as stopped.
pub fn sample_spacing(samples_text: &str) -> f64 {
    let mut rounds: Vec<u64> = samples(samples_text)
        .map(|sample| sample.at)
        .chain(cpu_samples(samples_text).map(|(at, _, _)| at))
        .collect();
    rounds.sort_unstable();
    rounds.dedup();
    let mut gaps: Vec<f64> = rounds
        .windows(2)
        .map(|pair| (pair[1] - pair[0]) as f64 / 1000.0)
        .collect();
    let observed = if gaps.is_empty() {
        0.0
    } else {
        median(&mut gaps)
    };
    sample_interval(samples_text).max(observed)
}

/// How busy the stack's services were over a window: in cores, together and
/// each, busiest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Busy {
    pub cores: f64,
    pub services: Vec<(String, f64)>,
    /// The services the sampler lists ([`listed_services`]) with no numeric
    /// CPU time over the window: a cgroup it did not resolve (`-`), a
    /// container recreated under another id, or one not running when it
    /// started. Their CPU is unknown, so it is not in `cores`.
    pub unknown: Vec<String>,
}

/// Every service the sampler lists when it starts: those it samples for
/// their memory (`#\tservice`) and those it samples for their CPU alone
/// (`#\tidle`).
pub fn listed_services(samples: &str) -> Vec<String> {
    let mut listed: Vec<String> = samples
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[..] {
                ["#", "service", service, _] | ["#", "idle", service] => {
                    Some(service.trim().to_string())
                }
                _ => None,
            }
        })
        .filter(|service| !service.is_empty())
        .collect();
    listed.sort();
    listed.dedup();
    listed
}

/// The stack's CPU over a span ([`cores_between`]): its cores, and the widest
/// interval between the samples it interpolated an end of the span between,
/// in ms (0 for an end a sample fell on).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpanLevel {
    pub cores: f64,
    pub gap_ms: u64,
}

/// The CPU the sampled services used between `start_ms` and `end_ms`
/// exactly, in cores: each service's CPU time at either end interpolated
/// between its samples on either side of it, which must be at most
/// `max_gap_ms` apart. The CPU time is cumulative, so across a gap in the
/// sampler's rounds the interpolation spreads the CPU of the gap over it,
/// each side of an end getting its share of the gap's time; how wide the gap
/// was is [`SpanLevel::gap_ms`]. `None` when no service was sampled so, and when a
/// service sampled within `max_gap_ms` of the span was not (a gap in the
/// sampler's rounds at an edge): its share would be left out unsaid, so the
/// span has no level rather than one too low. A service whose CPU time went
/// down between the samples
/// restarted, which is not idle: its share is infinite. [`busy_cores`]
/// instead divides the CPU time between the first and last sample within the
/// span by the time between them, which reads a burst between two samples a
/// second apart in a five-second round at up to twice its share of the round.
pub fn cores_between(
    samples_text: &str,
    start_ms: u64,
    end_ms: u64,
    max_gap_ms: u64,
) -> Option<SpanLevel> {
    if end_ms <= start_ms {
        return None;
    }
    let mut by_service: BTreeMap<&str, Vec<(u64, u64)>> = BTreeMap::new();
    for (at, service, cpu) in cpu_samples(samples_text) {
        by_service.entry(service).or_default().push((at, cpu));
    }
    // A service's CPU time at `at`, from its samples on either side of it.
    let at_time = |samples: &[(u64, u64)], at: u64| -> Option<(usize, f64, u64)> {
        let after = samples.partition_point(|sample| sample.0 < at);
        let later = samples.get(after)?;
        if later.0 == at {
            return Some((after, later.1 as f64, 0));
        }
        let earlier = samples.get(after.checked_sub(1)?)?;
        let gap = later.0 - earlier.0;
        if gap > max_gap_ms {
            return None;
        }
        let share = (at - earlier.0) as f64 / gap as f64;
        Some((
            after,
            earlier.1 as f64 + (later.1 as f64 - earlier.1 as f64) * share,
            gap,
        ))
    };
    let mut level: Option<SpanLevel> = None;
    for samples in by_service.values_mut() {
        samples.sort_unstable();
        let (Some((first, from, gap_from)), Some((last, to, gap_to))) =
            (at_time(samples, start_ms), at_time(samples, end_ms))
        else {
            let near = samples.iter().any(|(at, _)| {
                *at + max_gap_ms >= start_ms && *at <= end_ms.saturating_add(max_gap_ms)
            });
            if near {
                return None;
            }
            continue;
        };
        let restarted = samples[first.saturating_sub(1)..=last.min(samples.len() - 1)]
            .windows(2)
            .any(|pair| pair[1].1 < pair[0].1);
        let share = if restarted {
            f64::INFINITY
        } else {
            (to - from) / 1000.0 / (end_ms - start_ms) as f64
        };
        let level = level.get_or_insert(SpanLevel {
            cores: 0.0,
            gap_ms: 0,
        });
        level.cores += share;
        level.gap_ms = level.gap_ms.max(gap_from).max(gap_to);
    }
    level
}

/// The CPU the sampled services used between `start_ms` and `end_ms`, in
/// cores: each service's CPU time between its first and last sample of the
/// window over the time between them, summed over every service the sampler
/// watches (the limited ones and every other container of the stack). Only
/// services sampled over at least `min_span_ms` of the window count; `None`
/// when none was. A listed service that was not is [`Busy::unknown`]. A
/// service whose CPU time went down restarted during the window, which is not
/// idle: its share is infinite.
pub fn busy_cores(
    samples_text: &str,
    start_ms: u64,
    end_ms: u64,
    min_span_ms: u64,
) -> Option<Busy> {
    // Each service's first and last (time, CPU time) of the window.
    type Span = ((u64, u64), (u64, u64));
    let mut spans: BTreeMap<&str, Span> = BTreeMap::new();
    for (at, service, cpu) in cpu_samples(samples_text) {
        if at < start_ms || at > end_ms {
            continue;
        }
        spans
            .entry(service)
            .and_modify(|(first, last)| {
                if at < first.0 {
                    *first = (at, cpu);
                }
                if at >= last.0 {
                    *last = (at, cpu);
                }
            })
            .or_insert(((at, cpu), (at, cpu)));
    }
    let mut services: Vec<(String, f64)> = spans
        .iter()
        .filter(|(_, (first, last))| last.0.saturating_sub(first.0) >= min_span_ms.max(1))
        .map(|(service, (first, last))| {
            let share = if last.1 < first.1 {
                f64::INFINITY
            } else {
                (last.1 - first.1) as f64 / 1000.0 / (last.0 - first.0) as f64
            };
            (service.to_string(), share)
        })
        .collect();
    if services.is_empty() {
        return None;
    }
    services.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let unknown = listed_services(samples_text)
        .into_iter()
        .filter(|listed| !services.iter().any(|(service, _)| service == listed))
        .collect();
    Some(Busy {
        cores: services.iter().map(|(_, share)| share).sum(),
        services,
        unknown,
    })
}

/// The processes the kernel killed for memory between `start_ms` and
/// `end_ms`, by service: each service's largest count of the window less its
/// last count before it (see [`memory_peaks`]).
pub fn oom_kills(samples_text: &str, start_ms: u64, end_ms: u64) -> BTreeMap<String, u64> {
    memory_peaks(samples_text, start_ms, end_ms)
        .into_iter()
        .filter(|(_, peak)| peak.oom_kills > 0)
        .map(|(service, peak)| (service, peak.oom_kills))
        .collect()
}

/// The services the run script requires and found no running container of
/// when the sampler started (`#\tunsampled\t<service>`): nothing says their
/// memory or OOM kills.
pub fn unsampled_services(samples: &str) -> Vec<String> {
    samples
        .lines()
        .filter_map(|line| line.strip_prefix("#\tunsampled\t"))
        .map(|service| service.trim().to_string())
        .filter(|service| !service.is_empty())
        .collect()
}

/// The services the sampler watches and each one's memory limit in bytes (0
/// for none), from the lines it writes when it starts:
/// `#\tservice\t<service>\t<limit bytes>`.
pub fn sampled_services(samples: &str) -> BTreeMap<String, u64> {
    samples
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[..] {
                ["#", "service", service, limit] => {
                    Some((service.to_string(), limit.parse::<u64>().ok()?))
                }
                _ => None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time() -> Metric {
        Metric::capped_time("tally_seconds", Unit::Seconds, 0.0)
    }

    fn at(value: f64, calibration: f64) -> Recorded {
        Recorded {
            value,
            calibration: Some(calibration),
        }
    }

    /// `count` recorded runs of `value` at `calibration`.
    fn runs(value: f64, calibration: f64, count: usize) -> Vec<Recorded> {
        vec![at(value, calibration); count]
    }

    fn absolute(value: f64) -> Recorded {
        Recorded {
            value,
            calibration: None,
        }
    }

    fn verdict(metric: &Metric, value: f64, calibration: f64, recorded: &[Recorded]) -> Verdict {
        judge(metric, value, Some(calibration), recorded, 0.0).verdict
    }

    #[test]
    fn a_ticked_time_may_move_by_one_tick() {
        // 10% of 24 s is 2.4 s, less than the 15-second tick that ends the work.
        let ceremony = Metric::capped_time("key_ceremony_seconds", Unit::Seconds, 15.0);
        let recorded = runs(24.0, 1000.0, 3);
        let judged = judge(&ceremony, 39.0, Some(1000.0), &recorded, 0.0);
        assert_eq!(judged.verdict, Verdict::Within);
        assert_eq!(judged.allowed, Some(39.0));
        assert!((judged.tolerance.unwrap() - 0.625).abs() < 1e-9);
        assert_eq!(verdict(&ceremony, 39.5, 1000.0, &recorded), Verdict::Slower);
        // Past ten ticks the percentage is the larger allowance.
        let recorded = runs(250.0, 1000.0, 3);
        assert_eq!(
            verdict(&ceremony, 275.0, 1000.0, &recorded),
            Verdict::Within
        );
        assert_eq!(
            verdict(&ceremony, 276.0, 1000.0, &recorded),
            Verdict::Slower
        );
    }

    /// Review round 8: the 10,000-ballot tally of a release 10.1 lane took 106.5 s, one
    /// beat tick after its recorded runs' 91.5 s, and failed against 104.2 s allowed: the
    /// recorded runs, from a slower runner, were scaled down to 87.3 s before the tick was
    /// added. The tick (and the driver's one-second poll) is added after scaling, to no
    /// less than the recorded median; a 30% slower tally still fails.
    #[test]
    fn a_tally_one_tick_late_passes_and_thirty_percent_slower_fails() {
        let tally = Metric::capped_time("tally_seconds", Unit::Seconds, 16.0);
        // The lane's history and its run (calibrations 10,579 and 10,316: their mean).
        let recorded = [
            at(90.583, 10_067.455),
            at(106.555, 9_970.985),
            at(91.551, 9_821.344),
        ];
        let now = (10_579.0 + 10_316.0) / 2.0;
        assert_eq!(verdict(&tally, 106.532, now, &recorded), Verdict::Within);
        assert_eq!(
            verdict(&tally, 92.53 + 15.0, now, &recorded),
            Verdict::Within
        );
        assert_eq!(
            verdict(&tally, 91.551 * 1.3, now, &recorded),
            Verdict::Slower
        );
        // Recorded on a faster runner (12,700 signatures per second) and judged on a
        // slower one: the scaled baseline is 116.2 s.
        let recorded = runs(91.5, 12_700.0, 3);
        let scaled = 91.5 * 12_700.0 / 10_000.0;
        assert_eq!(
            verdict(&tally, scaled + 15.0, 10_000.0, &recorded),
            Verdict::Within
        );
        assert_eq!(
            verdict(&tally, scaled * 1.3, 10_000.0, &recorded),
            Verdict::Slower
        );
        // And the other way round: the beat's ticks are no shorter on a faster runner, up to
        // one tick's worth of the runners' difference and the tolerance (here 5%).
        let recorded = runs(91.5, 10_000.0, 3);
        assert_eq!(verdict(&tally, 106.5, 10_500.0, &recorded), Verdict::Within);
        assert_eq!(
            verdict(&tally, 91.5 * 1.3, 11_500.0, &recorded),
            Verdict::Slower
        );
        // Review round 10: 30 s recorded at 9,000 judged at 9,500 (28.4 s scaled): 45 s, one
        // tick late, passes against 28.4 + 1.6 + 16 = 46 s.
        let thirty = runs(30.0, 9_000.0, 3);
        let judged = judge(&tally, 45.0, Some(9_500.0), &thirty, 0.0);
        assert_eq!(judged.verdict, Verdict::Within);
        assert!((judged.allowed.unwrap() - 46.0).abs() < 1e-9, "{judged:?}");
        // The credit is one quantum at most: 27% faster, 91.5 s recorded is 72 s scaled, and
        // 106.5 s is more than 72 + 16 + 16.
        let judged = judge(&tally, 106.5, Some(12_700.0), &recorded, 0.0);
        assert_eq!(judged.verdict, Verdict::Slower);
        assert!((judged.allowed.unwrap() - (91.5 * 10.0 / 12.7 + 32.0)).abs() < 1e-9);
        // Review round 12 (1): a fixed overhead of 30 s on each tally, on a runner 15% faster
        // than the recorded runs' (their work 15% faster too), fails the 10,000-ballot tally
        // at both lines' sizes (46.4 s and 91.7 s): the allowance is the median as recorded
        // plus one quantum, the credit being less than a quantum here.
        for recorded_median in [46.4, 91.7] {
            let scaled = recorded_median / 1.15;
            let judged = judge(
                &tally,
                scaled + 30.0,
                Some(11_500.0),
                &runs(recorded_median, 10_000.0, 3),
                0.0,
            );
            assert_eq!(judged.verdict, Verdict::Slower, "{judged:?}");
            assert!(
                (judged.allowed.unwrap() - (recorded_median + 16.0)).abs() < 1e-9,
                "{judged:?}"
            );
        }
        // The credited allowance is never above the median as recorded plus one quantum (nor
        // the scaled median plus two), so a value later than that passes only within the
        // tolerance, as it would without the credit: granting the credit only to a value
        // within one quantum of the median as recorded would change no verdict.
        for recorded_median in [20.0, 46.4, 91.7, 160.0, 230.4, 333.5] {
            for faster in [0.7, 0.85, 1.0, 1.04, 1.15, 1.2, 1.4, 1.6] {
                let scaled = recorded_median / faster;
                let judged = judge(
                    &tally,
                    scaled,
                    Some(10_000.0 * faster),
                    &runs(recorded_median, 10_000.0, 3),
                    0.0,
                );
                let allowed = judged.allowed.unwrap();
                let bound = (scaled * 1.1).max(scaled.max(recorded_median) + 16.0);
                assert!(
                    allowed <= bound + 1e-9,
                    "{recorded_median} {faster}: {judged:?}"
                );
                assert!(allowed <= (scaled * 1.1).max(scaled + 32.0) + 1e-9);
            }
        }
        // Review round 11 (1): the credit was also capped at the tolerance's share of the
        // scaled median, so a tick-bound time one tick late failed on a runner 20% faster:
        // 30 s recorded is 25 s scaled, allowed 25 + 2.5 + 16 = 43.5 s, and 45 s failed. It
        // is allowed 25 + 5 + 16 = 46 s.
        let judged = judge(&tally, 45.0, Some(12_000.0), &runs(30.0, 10_000.0, 3), 0.0);
        assert_eq!(judged.verdict, Verdict::Within, "{judged:?}");
        assert!((judged.allowed.unwrap() - 46.0).abs() < 1e-9, "{judged:?}");
        // A value without a quantum is scaled as before.
        let spread = Metric::spread_time("ballot_box_fill_seconds", Unit::Seconds);
        assert_eq!(
            verdict(&spread, 91.5 * 1.15, 12_700.0, &recorded),
            Verdict::Slower
        );
    }

    /// Review round 10 (3): the CPU time at a span's ends is interpolated between the
    /// samples on either side; too far apart, or on one side only, they say nothing, and a
    /// counter that went down is a restart.
    #[test]
    fn cpu_time_is_interpolated_at_the_ends_of_a_span() {
        let text = "1000\tworker\tcpu\t0\n2000\tworker\tcpu\t2000000\n\
                    3000\tworker\tcpu\t2000000\n4000\tworker\tcpu\t2500000\n";
        // 1,500 to 3,500: 1 s of the first second's 2 cores and 0.25 s of the last's 0.5.
        let cores = |text: &str, start: u64, end: u64, gap: u64| {
            cores_between(text, start, end, gap).map(|level| level.cores)
        };
        let level = cores_between(text, 1_500, 3_500, 1_000).unwrap();
        assert!((level.cores - 1.25 / 2.0).abs() < 1e-9, "{level:?}");
        assert_eq!(level.gap_ms, 1_000);
        assert_eq!(cores(text, 1_500, 3_500, 999), None);
        assert_eq!(cores(text, 500, 3_500, 1_000), None);
        assert_eq!(cores(text, 1_500, 4_500, 1_000), None);
        let restarted = text.replace("3000\tworker\tcpu\t2000000", "3000\tworker\tcpu\t10");
        assert_eq!(cores(&restarted, 1_500, 3_500, 1_000), Some(f64::INFINITY));
        // Review round 11 (nit): a second service with a gap at an edge was left out of the
        // level unsaid. The span has no level; a service sampled far from it does not count.
        let gapped = format!("{text}1200\tother\tcpu\t0\n4000\tother\tcpu\t9000000\n");
        assert_eq!(cores(&gapped, 1_500, 3_500, 1_000), None);
        let gone = format!("{text}100\tother\tcpu\t0\n");
        assert!((cores(&gone, 1_500, 3_500, 1_000).unwrap() - 0.625).abs() < 1e-9);
    }

    #[test]
    fn a_first_run_has_no_baseline() {
        assert_eq!(verdict(&time(), 100.0, 1000.0, &[]), Verdict::NoBaseline);
    }

    /// Review round 4: one or two recorded runs could fail every later pull
    /// request; a key needs three before a value fails against them.
    #[test]
    fn no_value_fails_before_its_key_has_three_recorded_values() {
        for count in 1..MIN_RECORDED {
            let judged = judge(
                &time(),
                500.0,
                Some(1000.0),
                &runs(100.0, 1000.0, count),
                0.0,
            );
            assert_eq!(judged.verdict, Verdict::NoBaseline, "{count} recorded");
            assert_eq!(judged.recorded.len(), count);
        }
        assert_eq!(
            verdict(&time(), 500.0, 1000.0, &runs(100.0, 1000.0, MIN_RECORDED)),
            Verdict::Slower
        );
    }

    #[test]
    fn a_tally_ten_percent_slower_on_the_same_runner_passes_and_eleven_fails() {
        let recorded = runs(100.0, 1000.0, 3);
        assert_eq!(verdict(&time(), 110.0, 1000.0, &recorded), Verdict::Within);
        assert_eq!(verdict(&time(), 111.0, 1000.0, &recorded), Verdict::Slower);
    }

    #[test]
    fn a_slower_runner_is_allowed_proportionally_more_time() {
        // Half the signatures per second: twice the time is the same work.
        let recorded = runs(100.0, 1000.0, 3);
        let judged = judge(&time(), 200.0, Some(500.0), &recorded, 0.0);
        assert_eq!(judged.verdict, Verdict::Within);
        assert_eq!(judged.recorded, [200.0, 200.0, 200.0]);
        assert_eq!(verdict(&time(), 230.0, 500.0, &recorded), Verdict::Slower);
    }

    #[test]
    fn a_faster_runner_must_reach_a_proportionally_higher_rate() {
        let rate = Metric::new(
            "casts_per_second",
            Unit::BallotsPerSecond,
            Direction::Higher,
            Kind::Normalised(Calibration::MultiCore),
            LOAD_RULE,
        );
        let recorded = runs(100.0, 1000.0, 3);
        let judged = judge(&rate, 171.0, Some(2000.0), &recorded, 0.0);
        assert_eq!(judged.recorded, [200.0, 200.0, 200.0]);
        assert_eq!(judged.allowed, Some(170.0));
        assert_eq!(judged.verdict, Verdict::Within);
        assert_eq!(verdict(&rate, 169.0, 2000.0, &recorded), Verdict::Worse);
    }

    #[test]
    fn a_noisy_baseline_widens_the_tolerance_to_its_spread() {
        let recorded = [at(100.0, 1000.0), at(115.0, 1000.0), at(110.0, 1000.0)];
        let judged = judge(&time(), 125.0, Some(1000.0), &recorded, 0.0);
        assert_eq!(judged.verdict, Verdict::Within);
        assert!((judged.tolerance.unwrap() - 0.15).abs() < 1e-9);
        assert!((judged.allowed.unwrap() - 126.5).abs() < 1e-9);
    }

    #[test]
    fn one_slow_recorded_run_widens_the_tolerance_to_twenty_percent_at_most() {
        let recorded = [at(100.0, 1000.0), at(150.0, 1000.0), at(110.0, 1000.0)];
        let judged = judge(&time(), 140.0, Some(1000.0), &recorded, 0.0);
        assert_eq!(judged.verdict, Verdict::Slower);
        assert!((judged.tolerance.unwrap() - 0.20).abs() < 1e-9);
        assert!((judged.allowed.unwrap() - 132.0).abs() < 1e-9);
    }

    /// The measured OVCS 100,000-ballot tallies (run guide, "Measured"): 245,
    /// 249 and 233 s, on a runner signing about 9,500 times a second on one core.
    fn measured_tallies() -> Vec<Recorded> {
        vec![at(245.0, 9_500.0), at(249.0, 9_500.0), at(233.0, 9_500.0)]
    }

    /// Review round 5: the drift both rescaled the baseline and widened the
    /// tolerance by all of it, so at 10% drift a tally 20% slower than the
    /// runner's own baseline passed. The value is scaled once, by the mean
    /// rate, and its tolerance widened by half the drift.
    #[test]
    fn a_twenty_percent_tally_regression_at_ten_percent_drift_fails() {
        let tally = time();
        // Before the case 9,500 signatures a second, after it 8,550: 10%.
        let (before, after) = (9_500.0, 8_550.0);
        let drift = super::drift(before, after);
        assert!((drift - 0.10).abs() < 1e-9);
        let mean = (before + after) / 2.0;
        let judged = judge(&tally, 0.0, Some(mean), &measured_tallies(), drift);
        // The median, 245 s, scaled to the mean rate once.
        let baseline = 245.0 * 9_500.0 / mean;
        // The tallies' spread (249 / 233, 6.9%) is under 10%: 10% + 5% = 15%.
        assert!(
            (judged.tolerance.unwrap() - 0.15).abs() < 1e-9,
            "{judged:?}"
        );
        assert!((judged.drift.unwrap() - 0.05).abs() < 1e-9);
        assert!((judged.allowed.unwrap() - baseline * 1.15).abs() < 1e-9);
        let verdict =
            |seconds: f64| judge(&tally, seconds, Some(mean), &measured_tallies(), drift).verdict;
        assert_eq!(verdict(baseline), Verdict::Within);
        assert_eq!(verdict(baseline * 1.14), Verdict::Within);
        assert_eq!(verdict(baseline * 1.20), Verdict::Slower);
        // The old rule allowed it: 10% + the whole 10% drift over the same baseline.
        let old_allowed = baseline * (1.0 + 0.10 + drift);
        assert!(baseline * 1.20 <= std::hint::black_box(old_allowed) + 1e-9);
    }

    /// Review round 5: the widening never takes a tolerance past the metric's
    /// largest, and casts per second can no longer drop 41%.
    #[test]
    fn the_widened_tolerance_stops_at_the_metric_s_largest() {
        let rate = Metric::new(
            "casts_per_second",
            Unit::BallotsPerSecond,
            Direction::Higher,
            Kind::Normalised(Calibration::MultiCore),
            LOAD_RULE,
        );
        // The measured loads: 39.5 and 41.6 casts a second, and a slow third.
        let recorded = [at(39.5, 92_000.0), at(41.6, 92_000.0), at(30.0, 92_000.0)];
        // Their spread (41.6 / 30, 39%) already takes the tolerance to 30%: a
        // 9% drift widens it no further.
        let judged = judge(&rate, 30.0, Some(92_000.0), &recorded, 0.09);
        assert!(
            (judged.tolerance.unwrap() - 0.30).abs() < 1e-9,
            "{judged:?}"
        );
        assert_eq!(judged.drift, None);
        assert!((judged.allowed.unwrap() - 39.5 * 0.70).abs() < 1e-9);
        assert_eq!(
            judge(&rate, 39.5 * 0.69, Some(92_000.0), &recorded, 0.09).verdict,
            Verdict::Worse
        );
        // A steady history: 15% + 4.5% at a 9% drift.
        let steady = [at(39.5, 92_000.0), at(41.6, 92_000.0), at(40.0, 92_000.0)];
        let judged = judge(&rate, 30.0, Some(92_000.0), &steady, 0.09);
        assert!(
            (judged.tolerance.unwrap() - 0.195).abs() < 1e-9,
            "{judged:?}"
        );
        assert_eq!(judged.verdict, Verdict::Worse);
    }

    /// Review round 5: past the bound a value is unjudged, which fails its
    /// case on every run and is never recorded. Review round 6: a report-only
    /// value is never judged, so its drift leaves it report-only and fails
    /// nothing (the case does not record it).
    #[test]
    fn past_the_drift_bound_every_judged_normalised_value_is_unjudged_and_fails() {
        let recorded = measured_tallies();
        let judged = judge(&time(), 245.0, Some(9_500.0), &recorded, MAX_DRIFT);
        assert_eq!(judged.verdict, Verdict::Within);
        assert!((judged.drift.unwrap() - MAX_DRIFT / 2.0).abs() < 1e-9);
        let judged = judge(&time(), 245.0, Some(9_500.0), &recorded, 0.101);
        assert_eq!(judged.verdict, Verdict::Unjudged);
        assert!(judged.verdict.fails());
        assert!(!judged.verdict.records());
        assert_eq!(judged.allowed, None);
        let reported = judge(&time().report_only(), 245.0, Some(9_500.0), &recorded, 0.5);
        assert_eq!(reported.verdict, Verdict::ReportOnly);
        assert!(!reported.verdict.fails());
        assert_eq!(
            judge(&time(), 245.0, Some(9_500.0), &recorded, f64::NAN).verdict,
            Verdict::Unjudged
        );
        // Below the bound a report-only value is reported, whatever its value.
        assert_eq!(
            judge(&time().report_only(), 1e9, Some(9_500.0), &recorded, 0.09).verdict,
            Verdict::ReportOnly
        );
        // Absolute values are judged whatever the drift.
        let storage = Metric::storage("ballot_box_bytes_per_ballot");
        let bytes = vec![absolute(2_159.0); 3];
        let judged = judge(&storage, 2_159.0 * 1.03, None, &bytes, 0.9);
        assert_eq!(judged.verdict, Verdict::Slower);
        assert_eq!(judged.drift, None);
        assert_eq!(
            judge(&storage, 2_152.0, None, &bytes, 0.9).verdict,
            Verdict::Within
        );
    }

    /// Review round 5: a metric is judged by the drift of its own
    /// calibration: a single-core time by the one-core rate only.
    #[test]
    fn each_calibration_has_its_own_drift() {
        let before = Rates {
            single: 9_500.0,
            multi: 92_000.0,
        };
        // Other work on the host took cores; one core still signed as fast.
        let busy = Rates {
            single: 9_400.0,
            multi: 69_000.0,
        };
        assert!((before.drift(&busy, Calibration::SingleCore) - 0.0105).abs() < 1e-4);
        assert!((before.drift(&busy, Calibration::MultiCore) - 0.25).abs() < 1e-9);
        assert!(drift(0.0, 1.0).is_infinite());
    }

    #[test]
    fn absolute_values_are_never_scaled() {
        let storage = Metric::storage("bulletin_board_bytes_per_ballot");
        let bytes = [Recorded {
            value: 1000.0,
            calibration: Some(10.0),
        }];
        assert_eq!(
            judge(&storage, 1000.0, Some(20.0), &bytes, 0.0).recorded,
            [1000.0]
        );
    }

    #[test]
    fn memory_may_grow_by_ten_percent_or_sixty_four_mib_and_never_past_eighty_percent_of_the_limit()
    {
        let small = Metric::memory("trustee1", Some(100_000.0), Footprint::Process);
        let judge_at = |metric: &Metric, value: f64, recorded: f64| {
            judge(metric, value, None, &[absolute(recorded); 3], 0.0)
        };
        // 100 MiB recorded: the 64 MiB slack is the larger allowance.
        assert_eq!(judge_at(&small, 164.0, 100.0).verdict, Verdict::Within);
        assert_eq!(judge_at(&small, 165.0, 100.0).verdict, Verdict::Slower);
        // 1,000 MiB recorded: 10% is.
        assert_eq!(judge_at(&small, 1100.0, 1000.0).verdict, Verdict::Within);
        assert_eq!(judge_at(&small, 1101.0, 1000.0).verdict, Verdict::Slower);
        let limited = Metric::memory("windmill", Some(1000.0), Footprint::Process);
        let judged = judge_at(&limited, 801.0, 790.0);
        assert_eq!(judged.allowed, Some(800.0));
        assert_eq!(judged.verdict, Verdict::Slower);
        assert_eq!(
            judge(&limited, 801.0, None, &[], 0.0).verdict,
            Verdict::Slower
        );
        assert_eq!(
            judge(&limited, 700.0, None, &[], 0.0).verdict,
            Verdict::NoBaseline
        );
        assert_eq!(
            judge(&small, 700.0, None, &[absolute(100.0)], 0.0).verdict,
            Verdict::NoBaseline
        );
    }

    /// Review round 4: memory is noisy; the recorded peaks' spread widens its
    /// tolerance, up to 25%.
    #[test]
    fn memory_tolerance_widens_by_the_recorded_spread() {
        let windmill = Metric::memory("windmill", Some(100_000.0), Footprint::Process);
        // The measured Windmill peaks of three OVCS runs: 897, 998 and 807 MiB.
        let recorded = [absolute(897.0), absolute(998.0), absolute(807.0)];
        let judged = judge(&windmill, 1_100.0, None, &recorded, 0.0);
        // Spread 998 / 807 - 1 = 23.7% over the median 897: allowed 1,109.
        assert_eq!(judged.verdict, Verdict::Within);
        assert!((judged.allowed.unwrap() - 897.0 * (998.0 / 807.0)).abs() < 1e-6);
        let wide = [absolute(500.0), absolute(1_000.0), absolute(900.0)];
        let judged = judge(&windmill, 1_126.0, None, &wide, 0.0);
        assert!((judged.allowed.unwrap() - 1_125.0).abs() < 1e-6);
        assert_eq!(judged.verdict, Verdict::Slower);
    }

    #[test]
    fn memory_without_a_limit_is_report_only() {
        let keycloak = Metric::memory("keycloak", None, Footprint::Elastic);
        assert_eq!(keycloak.rule, Rule::ReportOnly);
        let recorded = vec![absolute(6_400.0); 3];
        let judged = judge(&keycloak, 10_600.0, None, &recorded, 0.0);
        assert_eq!(judged.verdict, Verdict::ReportOnly);
        assert!(!judged.verdict.fails());
        assert_eq!(judged.recorded, [6_400.0, 6_400.0, 6_400.0]);
    }

    #[test]
    fn an_elastic_footprint_is_judged_against_its_limit_only() {
        let postgres = Metric::memory("postgres", Some(4_096.0), Footprint::Elastic);
        let recorded = vec![absolute(413.0); 3];
        // 75 MiB over the median, which a process's peak may not grow by.
        let judged = judge(&postgres, 488.0, None, &recorded, 0.0);
        assert_eq!(judged.verdict, Verdict::Within);
        assert_eq!(judged.allowed, Some(4_096.0 * MEMORY_LIMIT_SHARE));
        assert_eq!(judged.recorded, [413.0, 413.0, 413.0]);
        assert_eq!(
            judge(&postgres, 3_300.0, None, &recorded, 0.0).verdict,
            Verdict::Slower
        );
        // Without history the limit still judges it.
        assert_eq!(
            judge(&postgres, 488.0, None, &[], 0.0).verdict,
            Verdict::Within
        );
    }

    #[test]
    fn report_only_values_are_never_judged() {
        let metric = Metric::new(
            "login_p50_ms",
            Unit::Milliseconds,
            Direction::Lower,
            Kind::Absolute,
            Rule::ReportOnly,
        );
        assert_eq!(
            verdict(&metric, 1e9, 1.0, &runs(1.0, 1.0, 3)),
            Verdict::ReportOnly
        );
        assert_eq!(
            judge(
                &time().report_only(),
                1e9,
                Some(1.0),
                &runs(1.0, 1.0, 3),
                0.09
            )
            .verdict,
            Verdict::ReportOnly
        );
    }

    #[test]
    fn only_values_of_the_same_key_count() {
        let ours = key("ovcs", "100000x10", "tally_seconds");
        let theirs = key("release-10.1", "100000x10", "tally_seconds");
        let history = json!({"version": 1, "entries": [
            {"key": theirs, "value": 50.0, "calibration": 1000.0},
            {"key": ours, "value": 100.0, "calibration": 1000.0},
            {"key": ours, "value": "slow", "calibration": 1000.0},
            {"key": "ovcs/100000x10/ballot_box_bytes_per_ballot", "value": 900.0, "calibration": null},
        ]});
        assert_eq!(recorded(&history, &ours), [at(100.0, 1000.0)]);
        assert_eq!(
            recorded(&history, "ovcs/100000x10/ballot_box_bytes_per_ballot"),
            [absolute(900.0)]
        );
    }

    #[test]
    fn the_history_keeps_the_last_five_values_of_a_key() {
        let ours = key("ovcs", "100000x10", "tally_seconds");
        let other = key("release-10.1", "100000x10", "tally_seconds");
        let mut history = with_entries(
            &empty_history(),
            &[json!({"key": other, "value": 1.0, "calibration": 1.0})],
        );
        for value in 1..=7 {
            history = with_entries(
                &history,
                &[json!({"key": ours, "value": f64::from(value), "calibration": 1.0})],
            );
        }
        let kept: Vec<f64> = recorded(&history, &ours)
            .iter()
            .map(|entry| entry.value)
            .collect();
        assert_eq!(kept, [3.0, 4.0, 5.0, 6.0, 7.0]);
        assert_eq!(recorded(&history, &other).len(), 1);
    }

    /// Review round 5: a re-run of a recording push recorded its commit twice.
    #[test]
    fn a_commit_already_recorded_is_not_recorded_again() {
        let ours = key("ovcs", "100000x10", "tally_seconds");
        let theirs = key("ovcs", "10000x10", "tally_seconds");
        let entry = |key: &str, value: f64, commit: &str| json!({"key": key, "value": value, "calibration": 9_500.0, "commit": commit});
        let history = with_entries(&empty_history(), &[entry(&ours, 245.0, "abc")]);
        let again = with_entries(
            &history,
            &[
                entry(&ours, 249.0, "abc"),
                entry(&theirs, 56.4, "abc"),
                entry(&ours, 233.0, "def"),
                entry(&ours, 240.0, ""),
            ],
        );
        let values = |key: &str| -> Vec<f64> {
            recorded(&again, key)
                .iter()
                .map(|entry| entry.value)
                .collect()
        };
        assert_eq!(values(&ours), [245.0, 233.0, 240.0]);
        assert_eq!(values(&theirs), [56.4]);
    }

    /// Review round 4: the history's version was never checked, and a
    /// corrupt entry was skipped. It fails closed instead.
    #[test]
    fn a_history_of_another_version_or_with_a_corrupt_entry_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("none.json");
        // Review round 5: a named history that is not there is an error, not
        // an empty history.
        let error = read_history(Some(&path)).unwrap_err().to_string();
        assert!(error.contains("names no file"), "{error}");
        assert_eq!(read_history(None).unwrap(), empty_history());
        let good = json!({"version": 1, "entries": [
            {"key": "ovcs/10000x10/tally_seconds", "value": 56.4, "calibration": 9400.0},
            {"key": "ovcs/10000x10/peak_memory_windmill", "value": 900.0, "calibration": null}]});
        std::fs::write(&path, good.to_string()).unwrap();
        assert_eq!(read_history(Some(&path)).unwrap(), good);
        for bad in [
            json!({"entries": 3}),
            json!({"version": 2, "entries": []}),
            json!({"version": 1, "entries": [{"key": "ovcs/10000x10/tally_seconds", "value": "slow"}]}),
            json!({"version": 1, "entries": [{"key": "tally_seconds", "value": 1.0}]}),
            json!({"version": 1, "entries": [{"key": "a/b/c", "value": 1.0, "calibration": -1.0}]}),
        ] {
            std::fs::write(&path, bad.to_string()).unwrap();
            let error = read_history(Some(&path)).unwrap_err().to_string();
            assert!(error.contains("is not a benchmark history"), "{error}");
        }
        std::fs::write(&path, "{").unwrap();
        assert!(read_history(Some(&path)).is_err());
    }

    #[test]
    fn memory_peaks_cover_only_the_window_and_count_its_oom_kills() {
        let samples = "\
#\tservice\twindmill\t6000
#\tservice\ttrustee1\t0
1000\twindmill\t500\t6000\t0
1000\ttrustee1\t300\t0\t2
2000\twindmill\t900\t6000\t0\t5000
2000\ttrustee1\t200\t0\t2
3000\twindmill\t700\t6000\t1
3000\ttrustee1\t250\t0\t2
4000\twindmill\t5000\t6000\t1
broken line
";
        let peaks = memory_peaks(samples, 1500, 3500);
        assert_eq!(
            peaks["windmill"],
            MemoryPeak {
                peak: 900,
                limit: Some(6000),
                oom_kills: 1
            }
        );
        assert_eq!(
            peaks["trustee1"],
            MemoryPeak {
                peak: 250,
                limit: None,
                oom_kills: 0
            }
        );
        assert!(memory_peaks(samples, 5000, 6000).is_empty());
        assert_eq!(
            sampled_services(samples),
            BTreeMap::from([("trustee1".to_string(), 0), ("windmill".to_string(), 6000)])
        );
    }

    /// Review round 5: the sampler writes its interval and each service's CPU
    /// time, which say when the stack has gone idle and when it stopped.
    #[test]
    fn the_samples_say_how_busy_the_services_were_and_when_the_sampler_last_wrote() {
        let samples = "\
#\tinterval\t2
#\tservice\twindmill\t6000
#\tservice\tpostgres\t0
1000\twindmill\t500\t6000\t0\t1000000
1000\tpostgres\t500\t0\t0\t-
3000\twindmill\t500\t6000\t0\t2000000
3000\tpostgres\t500\t0\t0\t300000
5000\twindmill\t500\t6000\t0\t2100000
5000\tpostgres\t500\t0\t0\t400000
7000\twindmill\t500\t6000\t0\t50000
";
        assert_eq!(sample_interval(samples), 2.0);
        assert_eq!(sample_interval("1000\tw\t1\t0\t0"), 1.0);
        assert_eq!(last_sample_ms(samples), Some(7000));
        assert_eq!(last_sample_ms(""), None);
        assert!(has_cpu_samples(samples));
        assert!(!has_cpu_samples("1000\tw\t1\t0\t0\n1000\tw\t1\t0\t0\t-"));
        let cores = |from, to| busy_cores(samples, from, to, 1000).unwrap().cores;
        // Windmill used 1 s of CPU in the 2 s to 3,000 ms: half a core.
        assert!((cores(0, 3000) - 0.5).abs() < 1e-9);
        // From 3,000 to 5,000 ms: 0.05 cores of Windmill and 0.05 of PostgreSQL.
        assert!((cores(3000, 5000) - 0.1).abs() < 1e-9);
        // Windmill's CPU time went down: it restarted, which is not idle.
        assert!(cores(5000, 7000).is_infinite());
        // A window no service was sampled over long enough says nothing.
        assert_eq!(busy_cores(samples, 3000, 3500, 1000), None);
        // The CPU column does not change the memory read.
        assert_eq!(memory_peaks(samples, 0, 9000)["windmill"].peak, 500);
    }

    /// Review round 6: the idle check summed only the seven services whose
    /// memory is sampled, so a busy Hasura, queue or object store read idle.
    /// Every container of the stack is sampled for its CPU, and the busiest
    /// are named.
    #[test]
    fn every_container_of_the_stack_counts_towards_how_busy_it_is() {
        let samples = "\
#\tinterval\t1
#\tservice\twindmill\t6000
#\tidle\tgraphql-engine
#\tidle\tminio
#\tunsampled\tkeycloak
1000\twindmill\t500\t6000\t0\t1000000
1000\tgraphql-engine\tcpu\t0
1000\tminio\tcpu\t-
3000\twindmill\t500\t6000\t0\t1100000
3000\tgraphql-engine\tcpu\t3000000
3000\tminio\tcpu\t-
";
        let busy = busy_cores(samples, 0, 3000, 1000).unwrap();
        assert!((busy.cores - 1.55).abs() < 1e-9, "{busy:?}");
        assert_eq!(busy.services[0].0, "graphql-engine");
        assert!((busy.services[0].1 - 1.5).abs() < 1e-9);
        assert_eq!(busy.services.len(), 2, "minio said no CPU time");
        // Review round 7: minio's unknown CPU counted as idle. It is named.
        assert_eq!(busy.unknown, ["minio"]);
        assert_eq!(
            listed_services(samples),
            ["graphql-engine", "minio", "windmill"]
        );
        // A CPU-only line is no memory sample, and names no sampled service.
        assert_eq!(memory_peaks(samples, 0, 9000).len(), 1);
        assert_eq!(sampled_services(samples).len(), 1);
        assert_eq!(unsampled_services(samples), ["keycloak"]);
        assert!(has_cpu_samples("1000\tminio\tcpu\t5"));
    }

    /// Review round 6: under docker stats a round takes seconds, more than
    /// three declared intervals, and a working sampler read as stopped. The
    /// spacing comes from the rounds themselves.
    #[test]
    fn the_samplers_spacing_is_what_its_rounds_show() {
        let mut samples = String::from("#\tinterval\t1\n");
        for round in 0..6u64 {
            let at = 1000 + round * 9000;
            samples.push_str(&format!(
                "{at}\twindmill\t1\t0\t0\n{at}\tpostgres\t1\t0\t0\n"
            ));
        }
        assert_eq!(sample_interval(&samples), 1.0);
        assert!((sample_spacing(&samples) - 9.0).abs() < 1e-9);
        // A sampler as fast as it says keeps its interval.
        assert_eq!(
            sample_spacing("#\tinterval\t2\n1000\tw\t1\t0\t0\n2000\tw\t1\t0\t0\n"),
            2.0
        );
        assert_eq!(sample_spacing(""), 1.0);
    }

    #[test]
    fn oom_kills_count_from_the_last_sample_before_the_window() {
        let samples = "1000\tw\t1\t0\t1\n2000\tw\t1\t0\t1\n3000\tw\t1\t0\t3\n3000\tp\t1\t0\t0\n";
        assert_eq!(
            oom_kills(samples, 0, 1500),
            BTreeMap::from([("w".to_string(), 1)])
        );
        assert!(oom_kills(samples, 1500, 2500).is_empty());
        assert_eq!(
            oom_kills(samples, 2500, 4000),
            BTreeMap::from([("w".to_string(), 2)])
        );
    }

    #[test]
    fn the_summary_is_a_table_of_value_allowed_and_verdict() {
        let metric = time();
        let judged = judge(&metric, 120.0, Some(1.0), &runs(100.0, 1.0, 3), 0.0);
        let entry = metric_entry(
            "ovcs/100000x10/tally_seconds",
            "A case",
            &metric,
            120.0,
            &judged,
        );
        assert_eq!(entry["verdict"], "slower");
        assert_eq!(entry["unit"], "s");
        assert_eq!(entry["kind"], "normalised");
        let text = summary(&json!({"metrics": [entry], "unjudged": false}));
        assert!(
            text.contains("| `ovcs/100000x10/tally_seconds` | 120 s | 110 s | **slower** |"),
            "{text}"
        );
    }

    /// Review round 4: unjudged and missing values are visible in the table
    /// and above it, and a widened tolerance says so.
    #[test]
    fn the_summary_shows_unjudged_missing_and_widened_values() {
        let metric = time();
        let unjudged = judge(&metric, 120.0, Some(1.0), &runs(100.0, 1.0, 3), 0.3);
        let widened = judge(&metric, 115.0, Some(1.0), &runs(100.0, 1.0, 3), 0.08);
        let entries = [
            metric_entry(
                "ovcs/10000x10/tally_seconds",
                "A",
                &metric,
                120.0,
                &unjudged,
            ),
            metric_entry(
                "ovcs/100000x10/tally_seconds",
                "B",
                &metric,
                115.0,
                &widened,
            ),
            missing_entry(
                "ovcs/100000x10/ballot_box_bytes_per_ballot",
                "B",
                &Metric::storage("ballot_box_bytes_per_ballot"),
                "STEP_ROBOT_BALLOT_BOX_PG_URL is not set",
            ),
        ];
        let cases = json!([
            {"case": "A", "remeasured": true, "drift": {"single": 0.3, "multi": 0.02},
             "idle": {"before": {"waited_seconds": 3.0, "idle": true, "cores": 0.41, "threshold": 0.75},
                      "after": {"waited_seconds": 180.0, "idle": false, "cores": 1.62, "threshold": 0.75,
                                "busiest": [{"service": "graphql-engine", "cores": 1.2},
                                            {"service": "windmill", "cores": null}]}}},
            {"case": "B", "remeasured": false, "drift": {"single": 0.08, "multi": null},
             "idle": {"before": {"waited_seconds": 0.0, "idle": null},
                      "after": {"waited_seconds": 12.4, "idle": true}}},
        ]);
        let text = summary(&json!({"metrics": entries, "unjudged": true, "cases": cases}));
        assert!(text.starts_with("**Runner too noisy to judge:**"), "{text}");
        assert!(text.contains("**Stack not idle:**"), "{text}");
        assert!(!text.contains("No history"), "{text}");
        assert!(text.contains("**Missing:**"), "{text}");
        assert!(text.contains("| 120 s | – | **unjudged** |"), "{text}");
        assert!(
            text.contains(
                "| 115 s | 114 s | **slower** (tolerance widened by 4.0 points for the runner's drift) |"
            ),
            "{text}"
        );
        assert!(
            text.contains("| A (calibrated again) | 3 s, 0.41 cores of 0.75 | **180 s, still busy, 1.62 cores of 0.75: graphql-engine 1.20, windmill restarted** | 30.0% | 2.0% |"),
            "{text}"
        );
        assert!(
            text.contains("| B | **not sampled** | 12 s | 8.0% | – |"),
            "{text}"
        );
        assert!(
            text.contains("| – | – | **missing**: STEP_ROBOT_BALLOT_BOX_PG_URL is not set |"),
            "{text}"
        );
        // Review round 6: an evicted history judged nothing without a word.
        let bare = summary(&json!({"metrics": [], "history": false}));
        assert!(
            bare.starts_with("**No history: nothing judged.**"),
            "{bare}"
        );
    }

    #[test]
    fn the_summary_says_why_an_unlimited_service_s_memory_is_report_only() {
        let memory = Metric::memory("keycloak", None, Footprint::Elastic);
        let judged = judge(&memory, 10_568.0, None, &[], 0.0);
        let entry = metric_entry(
            "release-10.1/100000x10/peak_memory_keycloak",
            "A case",
            &memory,
            10_568.0,
            &judged,
        );
        let text = summary(&json!({"metrics": [entry]}));
        assert!(text.contains("| 10568 MiB | – | report-only |"), "{text}");
        assert!(text.contains("without a memory limit"), "{text}");
        let limited = Metric::memory("windmill", Some(6_144.0), Footprint::Process);
        let judged = judge(&limited, 900.0, None, &[], 0.0);
        let entry = metric_entry("k", "A case", &limited, 900.0, &judged);
        let text = summary(&json!({"metrics": [entry]}));
        assert!(!text.contains("without a memory limit"), "{text}");
    }

    #[test]
    fn calibration_measures_positive_rates() {
        let (rates, rounds) = Rates::measure_rounds();
        assert!(rates.single > 0.0);
        assert!(rates.multi >= rates.single * 0.5);
        assert_eq!(rounds.len(), MULTI_ROUNDS);
        for round in &rounds {
            let took = round.end_ms - round.start_ms;
            assert!((4_900..9_000).contains(&took), "{round:?}");
            assert!(round.rate <= rates.multi);
        }
    }
}
