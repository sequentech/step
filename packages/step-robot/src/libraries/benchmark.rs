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
//! A case calibrates before and after its measured work. When either rate
//! moved by more than [`MAX_CALIBRATION_DRIFT`], the runner's speed changed
//! under the case: its normalised metrics are `discarded` (reported, neither
//! recorded nor failing); its absolute metrics are still judged and recorded.
//!
//! [`judge`] compares a value with the median of the recorded values of its
//! key (the last [`KEPT_RUNS`]), after scaling them to this runner, by the
//! metric's [`Rule`]. The history file holds every key's recorded values; a
//! run writes `benchmarks/history.json` (the history it read plus its own
//! values) and `benchmarks/run.json` to the results directory.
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
//!   "discarded": false,
//!   "metrics": [{
//!     "key": "<product>/<shape>/<metric>",
//!     "case": "<Robot test name>",
//!     "metric": "tally_seconds",
//!     "unit": "s | B | MiB | ballots/s | ms",
//!     "direction": "lower | higher",
//!     "kind": "normalised | absolute",
//!     "value": 231.4,
//!     "verdict": "no-baseline | within | slower | worse | report-only | discarded",
//!     "allowed": 254.5,
//!     "tolerance": 0.1,
//!     "recorded": [230.1]
//!   }]
//! }
//! ```
//!
//! `calibration` holds the first case's rates before its work and the last
//! case's after it; `discarded` is true when any case's were too far apart.
//! `allowed` and `tolerance` are null when nothing bounds the value
//! (`no-baseline`, `report-only`); `recorded` holds the values the run was
//! judged against, in the metric's unit and scaled to this runner. `slower`
//! fails a lower-is-better metric, `worse` a higher-is-better one.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use serde_json::{json, Value as Json};

/// The version of `run.json` and `history.json`.
pub const VERSION: u64 = 1;
/// How many recorded values a key keeps.
pub const KEPT_RUNS: usize = 5;
/// The most a calibration may move between the start and the end of a case.
pub const MAX_CALIBRATION_DRIFT: f64 = 0.05;
/// The least growth of a peak that fails a memory benchmark.
pub const MEMORY_TOLERANCE: f64 = 0.10;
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
/// How long each calibration round signs for.
const ROUND_SECONDS: f64 = 1.0;
/// Calibration rounds; the fastest counts, since other work on the host only slows a round.
const ROUNDS: usize = 5;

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
    /// median: the quantum of a time a periodic task advances.
    Recorded {
        tolerance: f64,
        max_tolerance: f64,
        slack: f64,
    },
    /// The memory peak of a service with a limit of `limit_mib`: more than
    /// [`MEMORY_LIMIT_SHARE`] of it fails, with or without history; with
    /// [`Footprint::Process`], so does more than the recorded median by
    /// [`MEMORY_TOLERANCE`] or [`MEMORY_SLACK_MIB`], whichever is more. A
    /// service without a limit is [`Rule::ReportOnly`]: its peak depends on the
    /// host's memory.
    Memory {
        limit_mib: f64,
        footprint: Footprint,
    },
    /// A bound measured in the same run (no history): past it fails.
    Limit(f64),
    /// Reported, never judged.
    ReportOnly,
}

/// What a service's working set mostly holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Footprint {
    /// The process's own memory, which the work it does sets.
    Process,
    /// A database's caches (shared buffers and the page cache it keeps
    /// active), which grow with what it has read up to what the host lets it
    /// keep: judged against its limit only.
    Cache,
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
};
/// Casting under load: 15%, widened to 30%.
pub const LOAD_RULE: Rule = Rule::Recorded {
    tolerance: 0.15,
    max_tolerance: 0.30,
    slack: 0.0,
};
/// Storage: 2%, widened to 5%.
pub const STORAGE_RULE: Rule = Rule::Recorded {
    tolerance: 0.02,
    max_tolerance: 0.05,
    slack: 0.0,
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

    /// A time of work in the capped services, judged by [`TIME_RULE`] with
    /// `tick` of slack: Windmill's beat advances that work once per tick, so
    /// the time moves by up to one tick with no change in the work.
    pub fn capped_time(name: &str, unit: Unit, tick: f64) -> Self {
        let rule = match TIME_RULE {
            Rule::Recorded {
                tolerance,
                max_tolerance,
                ..
            } => Rule::Recorded {
                tolerance,
                max_tolerance,
                slack: tick,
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
            &format!("{MEMORY_PREFIX}{}", service.replace('-', "_")),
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

/// The verdict on one value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// No recorded value of this key yet.
    NoBaseline,
    /// Within what the rule allows.
    Within,
    /// A lower-is-better value above what the rule allows.
    Slower,
    /// A higher-is-better value below what the rule allows.
    Worse,
    /// Reported, not judged.
    ReportOnly,
    /// Measured while the runner's speed changed: neither judged nor recorded.
    Discarded,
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
            Verdict::Discarded => "discarded",
        }
    }

    /// Whether the verdict fails the case.
    pub fn fails(self) -> bool {
        matches!(self, Verdict::Slower | Verdict::Worse)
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
    /// The recorded values, scaled to this runner.
    pub recorded: Vec<f64>,
}

/// Both calibrations: Ed25519 signatures per second on one core and on all.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rates {
    pub single: f64,
    pub multi: f64,
}

impl Rates {
    /// Measures both rates.
    pub fn measure() -> Self {
        Self {
            single: single_core(),
            multi: multi_core(),
        }
    }

    /// The rate `calibration` names.
    pub fn of(&self, calibration: Calibration) -> f64 {
        match calibration {
            Calibration::SingleCore => self.single,
            Calibration::MultiCore => self.multi,
        }
    }

    /// Whether either rate moved by more than [`MAX_CALIBRATION_DRIFT`] by
    /// `after`. Either discards every normalised value: other work that takes
    /// the host's cores also slows the CPU-capped services, though one core's
    /// rate does not show it.
    pub fn drifted(&self, after: &Self) -> bool {
        drift(self.single, after.single) > MAX_CALIBRATION_DRIFT
            || drift(self.multi, after.multi) > MAX_CALIBRATION_DRIFT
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
    (0..ROUNDS)
        .map(|_| {
            let start = Instant::now();
            let signed: u64 = std::thread::scope(|scope| {
                let workers: Vec<_> = (0..threads)
                    .map(|thread| scope.spawn(move || sign_for(thread)))
                    .collect();
                workers
                    .into_iter()
                    .map(|worker| worker.join().unwrap_or(0))
                    .sum()
            });
            signed as f64 / start.elapsed().as_secs_f64()
        })
        .fold(0.0, f64::max)
}

/// Signs for [`ROUND_SECONDS`]; how many signatures.
fn sign_for(thread: usize) -> u64 {
    let seed = [u8::try_from(thread % 256).unwrap_or(0); 32];
    let Ok(pair) = ring::signature::Ed25519KeyPair::from_seed_unchecked(&seed) else {
        return 0;
    };
    let start = Instant::now();
    let mut signed = 0u64;
    let mut message = [0u8; 64];
    while start.elapsed().as_secs_f64() < ROUND_SECONDS {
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

/// Ed25519 signatures per second on every core this process may use.
pub fn multi_core() -> f64 {
    signing_rate(std::thread::available_parallelism().map_or(1, std::num::NonZero::get))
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

/// Judges `value`, measured with `calibration` (the rate of the metric's own
/// calibration), against the `recorded` values of its key.
pub fn judge(
    metric: &Metric,
    value: f64,
    calibration: Option<f64>,
    recorded: &[Recorded],
    discarded: bool,
) -> Judgement {
    let mut scaled_values: Vec<f64> = recorded
        .iter()
        .map(|entry| scaled(metric, entry, calibration))
        .collect();
    let shown = scaled_values.clone();
    let judged = |verdict, allowed: Option<f64>, tolerance: Option<f64>| Judgement {
        verdict,
        allowed,
        tolerance,
        recorded: shown.clone(),
    };
    let beyond = |allowed: f64| match metric.direction {
        Direction::Lower if value > allowed => Verdict::Slower,
        Direction::Higher if value < allowed => Verdict::Worse,
        _ => Verdict::Within,
    };
    if discarded && matches!(metric.kind, Kind::Normalised(_)) {
        return judged(Verdict::Discarded, None, None);
    }
    match metric.rule {
        Rule::ReportOnly => judged(Verdict::ReportOnly, None, None),
        Rule::Limit(limit) => judged(beyond(limit), Some(limit), Some(0.0)),
        Rule::Recorded {
            tolerance,
            max_tolerance,
            slack,
        } => {
            if scaled_values.is_empty() {
                return judged(Verdict::NoBaseline, None, None);
            }
            let typical = median(&mut scaled_values);
            let (low, high) = (scaled_values[0], scaled_values[scaled_values.len() - 1]);
            let spread = if low > 0.0 { high / low - 1.0 } else { 0.0 };
            let tolerance = tolerance.max(spread.min(max_tolerance));
            let allowed = match metric.direction {
                Direction::Lower => (typical * (1.0 + tolerance)).max(typical + slack),
                Direction::Higher => (typical * (1.0 - tolerance)).min(typical - slack),
            };
            let tolerance = if typical > 0.0 {
                (allowed / typical - 1.0).abs()
            } else {
                tolerance
            };
            judged(beyond(allowed), Some(allowed), Some(tolerance))
        }
        Rule::Memory {
            limit_mib,
            footprint,
        } => {
            let ceiling = limit_mib * MEMORY_LIMIT_SHARE;
            let history =
                (footprint == Footprint::Process && !scaled_values.is_empty()).then(|| {
                    let typical = median(&mut scaled_values);
                    (
                        typical,
                        (typical * (1.0 + MEMORY_TOLERANCE)).max(typical + MEMORY_SLACK_MIB),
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
            judged(verdict, Some(allowed), tolerance)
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
    history["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["key"] == key)
        .filter_map(|entry| {
            Some(Recorded {
                value: entry["value"].as_f64().filter(|value| value.is_finite())?,
                calibration: entry["calibration"].as_f64().filter(|rate| *rate > 0.0),
            })
        })
        .collect()
}

/// `history` with `entries` appended, keeping the last [`KEPT_RUNS`] of each key.
pub fn with_entries(history: &Json, entries: &[Json]) -> Json {
    let mut all: Vec<Json> = history["entries"].as_array().cloned().unwrap_or_default();
    all.extend(entries.iter().cloned());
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

/// The history document at `path`; an empty history when there is none.
///
/// # Errors
/// When the file exists but is not a history document.
pub fn read_history(path: Option<&Path>) -> anyhow::Result<Json> {
    let Some(path) = path.filter(|path| path.is_file()) else {
        return Ok(empty_history());
    };
    let history: Json = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    if !history["entries"].is_array() {
        anyhow::bail!("{} has no list of entries", path.display());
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
        "recorded": judgement.recorded.iter().copied().map(round).collect::<Vec<_>>(),
    })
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
    let mut text =
        String::from("| Benchmark | Value | Allowed | Verdict |\n| --- | ---: | ---: | --- |\n");
    for metric in run["metrics"].as_array().into_iter().flatten() {
        let unit = metric["unit"].as_str().unwrap_or_default();
        let verdict = metric["verdict"].as_str().unwrap_or_default();
        let marked = if verdict == Verdict::Slower.as_str() || verdict == Verdict::Worse.as_str() {
            format!("**{verdict}**")
        } else {
            verdict.to_string()
        };
        let allowed = if metric["allowed"].is_null() {
            "–".to_string()
        } else {
            format!("{} {unit}", number(&metric["allowed"]))
        };
        text.push_str(&format!(
            "| `{}` | {} {unit} | {allowed} | {marked} |\n",
            metric["key"].as_str().unwrap_or_default(),
            number(&metric["value"]),
        ));
    }
    if run["discarded"] == json!(true) {
        text.push_str(
            "\nThe runner's speed moved by more than 5% during a case: its normalised values were discarded.\n",
        );
    }
    let unlimited = run["metrics"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|metric| {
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

/// Each service's memory between `start_ms` and `end_ms` (Unix milliseconds)
/// in the samples the run script writes, one line per service and sample:
/// `<unix ms>\t<service>\t<working set bytes>\t<limit bytes, 0 for none>\t<OOM kills so far>`.
/// The working set is the cgroup's `memory.current` less its inactive file
/// cache, as `docker stats` shows it. OOM kills count from the last sample
/// before the window.
pub fn memory_peaks(samples: &str, start_ms: u64, end_ms: u64) -> BTreeMap<String, MemoryPeak> {
    let mut peaks: BTreeMap<String, MemoryPeak> = BTreeMap::new();
    let mut before: BTreeMap<String, u64> = BTreeMap::new();
    for line in samples.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [at, service, bytes, limit, kills] = fields[..] else {
            continue;
        };
        let (Ok(at), Ok(bytes), Ok(limit), Ok(kills)) = (
            at.parse::<u64>(),
            bytes.parse::<u64>(),
            limit.parse::<u64>(),
            kills.parse::<u64>(),
        ) else {
            continue;
        };
        if at < start_ms {
            before.insert(service.to_string(), kills);
            continue;
        }
        if at > end_ms {
            continue;
        }
        let base = before.get(service).copied().unwrap_or(0);
        let peak = peaks.entry(service.to_string()).or_insert(MemoryPeak {
            peak: 0,
            limit: None,
            oom_kills: 0,
        });
        peak.peak = peak.peak.max(bytes);
        peak.limit = (limit > 0).then_some(limit);
        peak.oom_kills = peak.oom_kills.max(kills.saturating_sub(base));
    }
    peaks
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

    fn verdict(metric: &Metric, value: f64, calibration: f64, recorded: &[Recorded]) -> Verdict {
        judge(metric, value, Some(calibration), recorded, false).verdict
    }

    #[test]
    fn a_ticked_time_may_move_by_one_tick() {
        // 10% of 24 s is 2.4 s, less than the 15-second tick that ends the work.
        let ceremony = Metric::capped_time("key_ceremony_seconds", Unit::Seconds, 15.0);
        let recorded = [at(24.0, 1000.0)];
        let judged = judge(&ceremony, 39.0, Some(1000.0), &recorded, false);
        assert_eq!(judged.verdict, Verdict::Within);
        assert_eq!(judged.allowed, Some(39.0));
        assert!((judged.tolerance.unwrap() - 0.625).abs() < 1e-9);
        assert_eq!(verdict(&ceremony, 39.5, 1000.0, &recorded), Verdict::Slower);
        // Past ten ticks the percentage is the larger allowance.
        let recorded = [at(250.0, 1000.0)];
        assert_eq!(
            verdict(&ceremony, 275.0, 1000.0, &recorded),
            Verdict::Within
        );
        assert_eq!(
            verdict(&ceremony, 276.0, 1000.0, &recorded),
            Verdict::Slower
        );
    }

    #[test]
    fn a_first_run_has_no_baseline() {
        assert_eq!(verdict(&time(), 100.0, 1000.0, &[]), Verdict::NoBaseline);
    }

    #[test]
    fn a_tally_ten_percent_slower_on_the_same_runner_passes_and_eleven_fails() {
        let recorded = [at(100.0, 1000.0)];
        assert_eq!(verdict(&time(), 110.0, 1000.0, &recorded), Verdict::Within);
        assert_eq!(verdict(&time(), 111.0, 1000.0, &recorded), Verdict::Slower);
    }

    #[test]
    fn a_slower_runner_is_allowed_proportionally_more_time() {
        // Half the signatures per second: twice the time is the same work.
        let recorded = [at(100.0, 1000.0)];
        let judged = judge(&time(), 200.0, Some(500.0), &recorded, false);
        assert_eq!(judged.verdict, Verdict::Within);
        assert_eq!(judged.recorded, [200.0]);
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
        let recorded = [at(100.0, 1000.0)];
        let judged = judge(&rate, 171.0, Some(2000.0), &recorded, false);
        assert_eq!(judged.recorded, [200.0]);
        assert_eq!(judged.allowed, Some(170.0));
        assert_eq!(judged.verdict, Verdict::Within);
        assert_eq!(verdict(&rate, 169.0, 2000.0, &recorded), Verdict::Worse);
    }

    #[test]
    fn a_noisy_baseline_widens_the_tolerance_to_its_spread() {
        let recorded = [at(100.0, 1000.0), at(115.0, 1000.0), at(110.0, 1000.0)];
        let judged = judge(&time(), 125.0, Some(1000.0), &recorded, false);
        assert_eq!(judged.verdict, Verdict::Within);
        assert!((judged.tolerance.unwrap() - 0.15).abs() < 1e-9);
        assert!((judged.allowed.unwrap() - 126.5).abs() < 1e-9);
    }

    #[test]
    fn one_slow_recorded_run_widens_the_tolerance_to_twenty_percent_at_most() {
        let recorded = [at(100.0, 1000.0), at(150.0, 1000.0), at(110.0, 1000.0)];
        let judged = judge(&time(), 140.0, Some(1000.0), &recorded, false);
        assert_eq!(judged.verdict, Verdict::Slower);
        assert!((judged.tolerance.unwrap() - 0.20).abs() < 1e-9);
        assert!((judged.allowed.unwrap() - 132.0).abs() < 1e-9);
    }

    #[test]
    fn a_drifting_calibration_discards_normalised_values_but_not_absolute_ones() {
        let recorded = [at(100.0, 1000.0)];
        let judged = judge(&time(), 500.0, Some(1000.0), &recorded, true);
        assert_eq!(judged.verdict, Verdict::Discarded);
        assert!(!judged.verdict.fails());
        let storage = Metric::storage("ballot_box_bytes_per_ballot");
        let bytes = [Recorded {
            value: 1000.0,
            calibration: None,
        }];
        assert_eq!(
            judge(&storage, 1030.0, None, &bytes, true).verdict,
            Verdict::Slower
        );
        assert_eq!(
            judge(&storage, 1020.0, None, &bytes, true).verdict,
            Verdict::Within
        );
        assert!(drift(1000.0, 1051.0) > MAX_CALIBRATION_DRIFT);
        assert!(drift(1000.0, 951.0) < MAX_CALIBRATION_DRIFT);
    }

    #[test]
    fn either_rate_drifting_discards_the_case() {
        let before = Rates {
            single: 10_000.0,
            multi: 90_000.0,
        };
        // A build on the host took the cores; one core still signed as fast.
        let busy = Rates {
            single: 10_100.0,
            multi: 80_000.0,
        };
        assert!(before.drifted(&busy));
        let slower_core = Rates {
            single: 9_400.0,
            multi: 89_000.0,
        };
        assert!(before.drifted(&slower_core));
        let steady = Rates {
            single: 10_200.0,
            multi: 86_000.0,
        };
        assert!(!before.drifted(&steady));
    }

    #[test]
    fn absolute_values_are_never_scaled() {
        let storage = Metric::storage("bulletin_board_bytes_per_ballot");
        let bytes = [Recorded {
            value: 1000.0,
            calibration: Some(10.0),
        }];
        assert_eq!(
            judge(&storage, 1000.0, Some(20.0), &bytes, false).recorded,
            [1000.0]
        );
    }

    #[test]
    fn memory_may_grow_by_ten_percent_or_sixty_four_mib_and_never_past_eighty_percent_of_the_limit()
    {
        let absolute = |value| Recorded {
            value,
            calibration: None,
        };
        let small = Metric::memory("trustee1", Some(100_000.0), Footprint::Process);
        // 100 MiB recorded: the 64 MiB slack is the larger allowance.
        assert_eq!(
            judge(&small, 164.0, None, &[absolute(100.0)], false).verdict,
            Verdict::Within
        );
        assert_eq!(
            judge(&small, 165.0, None, &[absolute(100.0)], false).verdict,
            Verdict::Slower
        );
        // 1,000 MiB recorded: 10% is.
        assert_eq!(
            judge(&small, 1100.0, None, &[absolute(1000.0)], false).verdict,
            Verdict::Within
        );
        assert_eq!(
            judge(&small, 1101.0, None, &[absolute(1000.0)], false).verdict,
            Verdict::Slower
        );
        let limited = Metric::memory("windmill", Some(1000.0), Footprint::Process);
        let judged = judge(&limited, 801.0, None, &[absolute(790.0)], false);
        assert_eq!(judged.allowed, Some(800.0));
        assert_eq!(judged.verdict, Verdict::Slower);
        assert_eq!(
            judge(&limited, 801.0, None, &[], false).verdict,
            Verdict::Slower
        );
        assert_eq!(
            judge(&limited, 700.0, None, &[], false).verdict,
            Verdict::NoBaseline
        );
        assert_eq!(
            judge(&small, 700.0, None, &[], false).verdict,
            Verdict::NoBaseline
        );
    }

    #[test]
    fn memory_without_a_limit_is_report_only() {
        let keycloak = Metric::memory("keycloak", None, Footprint::Process);
        assert_eq!(keycloak.rule, Rule::ReportOnly);
        let recorded = [Recorded {
            value: 6_400.0,
            calibration: None,
        }];
        let judged = judge(&keycloak, 10_600.0, None, &recorded, false);
        assert_eq!(judged.verdict, Verdict::ReportOnly);
        assert!(!judged.verdict.fails());
        assert_eq!(judged.recorded, [6_400.0]);
    }

    #[test]
    fn a_database_cache_is_judged_against_its_limit_only() {
        let postgres = Metric::memory("postgres", Some(4_096.0), Footprint::Cache);
        let recorded = [Recorded {
            value: 413.0,
            calibration: None,
        }];
        // 75 MiB over the median, which a process's peak may not grow by.
        let judged = judge(&postgres, 488.0, None, &recorded, false);
        assert_eq!(judged.verdict, Verdict::Within);
        assert_eq!(judged.allowed, Some(4_096.0 * MEMORY_LIMIT_SHARE));
        assert_eq!(judged.recorded, [413.0]);
        assert_eq!(
            judge(&postgres, 3_300.0, None, &recorded, false).verdict,
            Verdict::Slower
        );
        // Without history the limit still judges it.
        assert_eq!(
            judge(&postgres, 488.0, None, &[], false).verdict,
            Verdict::Within
        );
    }

    #[test]
    fn a_limit_measured_in_the_run_bounds_the_value_without_history() {
        let scaling = Metric::new(
            "tally_ms_per_ballot",
            Unit::Milliseconds,
            Direction::Lower,
            Kind::Normalised(Calibration::SingleCore),
            Rule::Limit(1.3),
        );
        let judged = judge(&scaling, 1.31, Some(1.0), &[at(1.0, 1.0)], false);
        assert_eq!(judged.verdict, Verdict::Slower);
        assert_eq!(judged.allowed, Some(1.3));
        assert_eq!(verdict(&scaling, 1.29, 1.0, &[]), Verdict::Within);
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
            verdict(&metric, 1e9, 1.0, &[at(1.0, 1.0)]),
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
            [Recorded {
                value: 900.0,
                calibration: None
            }]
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

    #[test]
    fn a_missing_history_file_is_an_empty_history() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("none.json");
        assert_eq!(read_history(Some(&path)).unwrap(), empty_history());
        assert_eq!(read_history(None).unwrap(), empty_history());
        std::fs::write(&path, "{\"entries\": 3}").unwrap();
        assert!(read_history(Some(&path)).is_err());
    }

    #[test]
    fn memory_peaks_cover_only_the_window_and_count_its_oom_kills() {
        let samples = "\
1000\twindmill\t500\t6000\t0
1000\ttrustee1\t300\t0\t2
2000\twindmill\t900\t6000\t0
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
    }

    #[test]
    fn the_summary_is_a_table_of_value_allowed_and_verdict() {
        let metric = time();
        let judged = judge(&metric, 120.0, Some(1.0), &[at(100.0, 1.0)], false);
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
        let text = summary(&json!({"metrics": [entry], "discarded": false}));
        assert!(
            text.contains("| `ovcs/100000x10/tally_seconds` | 120 s | 110 s | **slower** |"),
            "{text}"
        );
    }

    #[test]
    fn the_summary_says_why_an_unlimited_service_s_memory_is_report_only() {
        let memory = Metric::memory("keycloak", None, Footprint::Process);
        let judged = judge(&memory, 10_568.0, None, &[], false);
        let entry = metric_entry(
            "release-10.1/100000x10/peak_memory_keycloak",
            "A case",
            &memory,
            10_568.0,
            &judged,
        );
        let text = summary(&json!({"metrics": [entry], "discarded": false}));
        assert!(text.contains("| 10568 MiB | – | report-only |"), "{text}");
        assert!(text.contains("without a memory limit"), "{text}");
        let limited = Metric::memory("windmill", Some(6_144.0), Footprint::Process);
        let judged = judge(&limited, 900.0, None, &[], false);
        let entry = metric_entry("k", "A case", &limited, 900.0, &judged);
        let text = summary(&json!({"metrics": [entry], "discarded": false}));
        assert!(!text.contains("without a memory limit"), "{text}");
    }

    #[test]
    fn calibration_measures_positive_rates() {
        let rates = Rates::measure();
        assert!(rates.single > 0.0);
        assert!(rates.multi >= rates.single * 0.5);
    }
}
