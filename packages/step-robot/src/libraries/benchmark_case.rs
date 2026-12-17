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
//! and the case reads the samples of its own window when it ends.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value as Json};

use super::benchmark::{
    self, Direction, Footprint, Kind, Metric, Rates, Recorded, Rule, Unit, Verdict, MIB,
};
use super::benchmark_storage::Store;
use super::journeys::client;
use super::py::assertion;
use crate::exec::Ctx;
use crate::library::Failure;

/// The variable naming the recorded history a run is judged against.
pub const HISTORY_VARIABLE: &str = "STEP_ROBOT_BENCHMARK_HISTORY";
/// The variable that says this run's values become the recorded history
/// (`true` on a push to the base branch): an unjudged value then fails, so
/// the history never stops silently.
pub const RECORD_VARIABLE: &str = "STEP_ROBOT_BENCHMARK_RECORD";
/// How long a case waits for the memory sampler to pass its end.
const MEMORY_SAMPLE_WAIT: Duration = Duration::from_secs(10);
/// Windmill's beat reviews the boards every 15 seconds by default on both
/// lines (`review_boards_interval`): that tick advances the key ceremony and
/// the tally and starts the post-tally task, so their times move by up to one
/// tick with no change in the work.
pub const TICK_SECONDS: f64 = 15.0;
/// The services the run scripts sample (both lines') whose working set grows
/// into what they are let keep, judged against their limit only: PostgreSQL's
/// shared buffers and the page cache it keeps active (700 MiB apart between
/// two OVCS runs of the same work), immudb's in-memory index and page cache
/// (929 to 1,050 MiB in three 10.1 runs), and Keycloak's JVM heap, which it
/// collects when it likes.
const ELASTIC: &[&str] = &[
    "postgres",
    "postgres-b4v6",
    "postgres-b3",
    "immudb",
    "keycloak",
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
/// Windmill's beat, so their difference moves by up to two ticks.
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
        per_ballot(2.0 * TICK_SECONDS),
    ))
}

/// One benchmark case in progress.
pub struct Case {
    pub profile: Profile,
    name: String,
    started_ms: u64,
    before: Rates,
    values: Vec<(Metric, f64)>,
    /// The tally the case measured: seconds and ballots.
    tallied: Option<(f64, i64)>,
    /// Required metrics absent by design in this run, with why.
    excused: Vec<(String, String)>,
    /// The memory metrics the case requires: one per limited service sampled.
    required_memory: Vec<String>,
    /// What fails the case besides its metrics, e.g. refused casts. A case
    /// with any measured something other than what it meant to: its values
    /// are judged and shown, and never recorded.
    failures: Vec<String>,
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
    /// The 10,000-ballot tally.
    scaling: Option<Tallied>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn product() -> String {
    super::product::product().unwrap_or_default()
}

fn directory() -> PathBuf {
    client::output_dir().join(benchmark::DIRECTORY)
}

/// Whether this run's values become the recorded history.
fn recording() -> bool {
    std::env::var(RECORD_VARIABLE).is_ok_and(|value| value == "true" || value == "1")
}

impl Case {
    /// Starts a case: calibrates the runner before its work.
    pub fn start(profile: Profile, name: &str) -> Self {
        let before = Rates::measure();
        Self {
            profile,
            name: name.to_string(),
            started_ms: now_ms(),
            before,
            values: Vec::new(),
            tallied: None,
            excused: Vec::new(),
            required_memory: Vec::new(),
            failures: Vec::new(),
        }
    }

    /// A case started without calibrating, for tests.
    #[cfg(test)]
    fn start_at(profile: Profile) -> Self {
        Self {
            profile,
            name: String::new(),
            started_ms: 0,
            before: Rates {
                single: 1.0,
                multi: 1.0,
            },
            values: Vec::new(),
            tallied: None,
            excused: Vec::new(),
            required_memory: Vec::new(),
            failures: Vec::new(),
        }
    }

    /// The runner's rates before the case's work.
    pub fn before(&self) -> Rates {
        self.before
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

    /// Ends the case for `shape`: calibrates again, reads the memory samples,
    /// judges every value, writes the run's files and fails on any regression.
    ///
    /// # Errors
    /// Values worse than their recorded runs allow, required values not
    /// measured, unjudged values in a recording run, OOM kills, a history
    /// that is not valid, or the files not being written.
    pub fn finish(mut self, ctx: &mut Ctx<'_>, shape: &str) -> Result<(), Failure> {
        let after = Rates::measure();
        let ended_ms = now_ms();
        if self.profile == Profile::FullTally {
            self.read_memory(ctx, ended_ms);
        }
        let mut guard = SESSION
            .lock()
            .map_err(|_| Failure::fail("The benchmark session is poisoned"))?;
        let session = guard.get_or_insert_with(Session::default);
        if session.history.is_none() {
            let path = std::env::var(HISTORY_VARIABLE)
                .ok()
                .filter(|path| !path.is_empty())
                .map(PathBuf::from);
            session.history = Some(benchmark::read_history(path.as_deref()).map_err(|error| {
                Failure::fail(format!(
                    "{error:#}. Nothing is judged against it; replace it deliberately (see \
                     \"Benchmarks\" in the battery's run guide)."
                ))
            })?);
        }
        let history = session
            .history
            .clone()
            .unwrap_or_else(benchmark::empty_history);
        let drift = self.before.drift(&after);
        ctx.info(format!(
            "The runner signed {:.0} Ed25519 signatures per second on one core and {:.0} on all \
             before the case, {:.0} and {:.0} after: a drift of {:.1}%.",
            self.before.single,
            self.before.multi,
            after.single,
            after.multi,
            drift * 100.0
        ));
        let product = product();
        let commit = std::env::var("GITHUB_SHA").unwrap_or_default();
        let recorded_at = chrono::Utc::now().to_rfc3339();
        let single = (self.before.single + after.single) / 2.0;
        self.add_marginal(session, single);
        let valid = self.failures.is_empty();
        let mut failed = Vec::new();
        let mut unjudged = Vec::new();
        for (metric, value) in &self.values {
            let key = benchmark::key(&product, shape, &metric.name);
            let calibration = match metric.kind {
                Kind::Normalised(which) => Some((self.before.of(which) + after.of(which)) / 2.0),
                Kind::Absolute => None,
            };
            let recorded: Vec<Recorded> = benchmark::recorded(&history, &key);
            let judgement = benchmark::judge(metric, *value, calibration, &recorded, drift);
            let entry = benchmark::metric_entry(&key, &self.name, metric, *value, &judgement);
            let line = describe(&entry);
            if judgement.verdict.fails() {
                failed.push(line);
            } else {
                ctx.info(line);
            }
            if judgement.verdict == Verdict::Unjudged {
                unjudged.push(metric.name.clone());
            }
            session.metrics.push(entry);
            if valid && judgement.verdict.records() {
                session.entries.push(json!({
                    "key": key,
                    "value": value,
                    "calibration": calibration,
                    "drift": benchmark::round_drift(drift),
                    "commit": commit,
                    "recorded_at": recorded_at,
                }));
            }
        }
        for (name, reason) in self.missing(&product) {
            let key = benchmark::key(&product, shape, &name);
            let entry = benchmark::missing_entry(&key, &self.name, &placeholder(&name), &reason);
            failed.push(format!("{key}: not measured ({reason})"));
            session.metrics.push(entry);
        }
        for (name, reason) in &self.excused {
            ctx.info(format!("{name} is not measured in this run: {reason}."));
        }
        if !unjudged.is_empty() {
            let message = format!(
                "The runner's speed moved by {:.1}% during the case, more than the {:.0}% a \
                 normalised value can be judged with: {} unjudged, neither judged nor recorded.",
                drift * 100.0,
                benchmark::MAX_JUDGED_DRIFT * 100.0,
                unjudged.join(", ")
            );
            if recording() {
                failed.push(format!(
                    "{message} This run records the history ({RECORD_VARIABLE}), which must not \
                     stop silently: run it again on a quieter runner."
                ));
            } else {
                ctx.warn(message);
            }
        } else if drift > benchmark::MAX_CALIBRATION_DRIFT {
            ctx.warn(format!(
                "The runner's speed moved by {:.1}% during the case: its normalised values were \
                 judged with their tolerance widened by that drift.",
                drift * 100.0
            ));
        }
        if !valid {
            ctx.warn("The case failed besides its metrics: its values are not recorded.");
        }
        session.drift = session.drift.max(drift);
        session.unjudged |= !unjudged.is_empty();
        session.first_before.get_or_insert(self.before);
        session.last_after = Some(after);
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
                let reason = if name.ends_with("_bytes_per_ballot") {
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

    /// The 10,000-ballot tally becomes the session's reference; the
    /// 100,000-ballot one adds its marginal cost per ballot over it.
    fn add_marginal(&mut self, session: &mut Session, calibration: f64) {
        let Some((seconds, ballots)) = self.tallied else {
            return;
        };
        let tallied = Tallied {
            seconds,
            ballots,
            calibration,
        };
        match self.profile {
            Profile::ScalingTally => session.scaling = Some(tallied),
            Profile::FullTally => match session
                .scaling
                .and_then(|smaller| marginal(&smaller, &tallied))
            {
                Some((value, slack)) => self.record(
                    Metric::capped_time(metrics::TALLY_MARGINAL, Unit::Milliseconds, slack),
                    value,
                ),
                None => self.excuse(
                    metrics::TALLY_MARGINAL,
                    "the 10,000-ballot case did not tally fewer ballots before it in this run"
                        .into(),
                ),
            },
            Profile::CastLoad => {}
        }
    }

    /// Adds each sampled service's peak memory over the case, requires one of
    /// every limited service the sampler watches, and fails the case on any
    /// OOM kill or when nothing was sampled.
    fn read_memory(&mut self, ctx: &mut Ctx<'_>, ended_ms: u64) {
        let path = directory().join(benchmark::MEMORY_FILE);
        let waited = Instant::now();
        let samples = loop {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let last = text
                .lines()
                .filter_map(|line| line.split('\t').next()?.parse::<u64>().ok())
                .max()
                .unwrap_or(0);
            if last >= ended_ms || waited.elapsed() >= MEMORY_SAMPLE_WAIT {
                break text;
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        let services = benchmark::sampled_services(&samples);
        let peaks = benchmark::memory_peaks(&samples, self.started_ms, ended_ms);
        if services.is_empty() {
            self.failures.push(format!(
                "No memory sampler watched this case ({} names no service): its memory and OOM \
                 kills cannot be judged. The run script samples them while the plurality lane runs.",
                path.display()
            ));
        }
        self.required_memory = services
            .iter()
            .filter(|(_, limit)| **limit > 0)
            .map(|(service, _)| benchmark::memory_metric(service))
            .collect();
        for (service, peak) in peaks {
            if peak.oom_kills > 0 {
                self.failures.push(format!(
                    "The kernel killed {} process(es) of {service} for lack of memory during the case",
                    peak.oom_kills
                ));
            }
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
        ctx.info(format!(
            "The memory sampler watched {} service(s) during the case.",
            services.len()
        ));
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
    match load {
        None => format!("{electorate}x{areas}"),
        Some(plan) => format!(
            "{electorate}x{areas}-{}voters-{}s",
            plan.concurrency,
            plan.measured.as_secs()
        ),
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
            profile: Profile::ScalingTally,
            name: "A case".into(),
            started_ms: 0,
            before: Rates {
                single: 1.0,
                multi: 1.0,
            },
            values: Vec::new(),
            tallied: None,
            excused: Vec::new(),
            required_memory: vec!["peak_memory_windmill".into()],
            failures: Vec::new(),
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
        assert!((slack - 1000.0 / 3000.0).abs() < 1e-9);
        let (second, _) = marginal(&tally(53.3, 10_000), &tally(249.0, 100_000)).unwrap();
        let (third, _) = marginal(&tally(55.0, 10_000), &tally(233.0, 100_000)).unwrap();
        let metric = Metric::capped_time(metrics::TALLY_MARGINAL, Unit::Milliseconds, slack);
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
