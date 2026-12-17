// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A benchmark case: the values one Robot case measures, judged when it ends
//! (see [`super::benchmark`]), and the run's benchmark files.
//!
//! The run's cases share one [`Session`] in the process: the history read
//! from `STEP_ROBOT_BENCHMARK_HISTORY`, the metrics judged so far, the first
//! and last calibrations, and the 10,000-ballot tally the 100,000-ballot one
//! is held to. After each case the session rewrites `benchmarks/run.json`,
//! `benchmarks/history.json` and `benchmarks/summary.md`.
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
use super::journeys::client;
use super::py::assertion;
use crate::exec::Ctx;
use crate::library::Failure;

/// The variable naming the recorded history a run is judged against.
pub const HISTORY_VARIABLE: &str = "STEP_ROBOT_BENCHMARK_HISTORY";
/// The 100,000-ballot tally may take this many times the 10,000-ballot one's time per ballot.
pub const SCALING_LIMIT: f64 = 1.3;
/// How long a case waits for the memory sampler to pass its end.
const MEMORY_SAMPLE_WAIT: Duration = Duration::from_secs(10);
/// Windmill's beat reviews the boards every 15 seconds by default on both
/// lines (`review_boards_interval`): that tick advances the key ceremony and
/// the tally and starts the post-tally task, so their times move by up to one
/// tick with no change in the work.
pub const TICK_SECONDS: f64 = 15.0;
/// The database services the run scripts sample (both lines'), whose working
/// set is mostly caches: PostgreSQL's shared buffers and the page cache it
/// keeps active (700 MiB apart between two OVCS runs of the same work), and
/// immudb's in-memory index and page cache (929 to 1,050 MiB in three 10.1 runs).
const DATABASES: &[&str] = &["postgres", "postgres-b4v6", "postgres-b3", "immudb"];

/// Metric names.
pub mod metrics {
    pub const VOTER_IMPORT: &str = "voter_import_seconds";
    pub const BALLOT_BOX_FILL: &str = "ballot_box_fill_seconds";
    pub const KEY_CEREMONY: &str = "key_ceremony_seconds";
    pub const TALLY: &str = "tally_seconds";
    pub const TALLY_PER_BALLOT: &str = "tally_ms_per_ballot";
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
    /// The 10,000-ballot tally the 100,000-ballot one is compared with.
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
        let storage = |store| metric == super::benchmark_storage::Store::metric(store);
        use super::benchmark_storage::Store;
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
                    MIXING,
                    DECRYPTION,
                    RESULTS,
                    RESULTS_DOCUMENTS,
                ]
                .contains(&metric)
                    || storage(Store::BallotBox)
                    || storage(Store::BulletinBoard)
            }
        }
    }
}

/// Unix time in milliseconds.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// One benchmark case in progress.
pub struct Case {
    pub profile: Profile,
    name: String,
    started_ms: u64,
    before: Rates,
    values: Vec<(Metric, f64)>,
    /// What fails the case besides its metrics, e.g. refused casts.
    failures: Vec<String>,
}

/// The run's benchmark state, shared by its cases.
#[derive(Default)]
struct Session {
    history: Option<Json>,
    first_before: Option<Rates>,
    last_after: Option<Rates>,
    discarded: bool,
    metrics: Vec<Json>,
    entries: Vec<Json>,
    /// The 10,000-ballot tally's time per ballot, in ms.
    scaling_reference: Option<f64>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn product() -> String {
    super::product::product().unwrap_or_default()
}

fn directory() -> PathBuf {
    client::output_dir().join(benchmark::DIRECTORY)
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
            failures: Vec::new(),
        }
    }

    /// The runner's rates before the case's work.
    pub fn before(&self) -> Rates {
        self.before
    }

    /// Records `value` of `metric` when the case's profile measures it.
    pub fn record(&mut self, metric: Metric, value: f64) {
        if self.profile.measures(&metric.name) && value.is_finite() {
            self.values.push((metric, value));
        }
    }

    /// Something besides the metrics that fails the case when it ends.
    pub fn fail_with(&mut self, reason: String) {
        self.failures.push(reason);
    }

    /// Ends the case for `shape`: calibrates again, reads the memory samples,
    /// judges every value, writes the run's files and fails on any regression.
    ///
    /// # Errors
    /// Values worse than their recorded runs allow, OOM kills, or the files
    /// not being written.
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
            session.history = Some(
                benchmark::read_history(path.as_deref())
                    .map_err(|error| Failure::fail(error.to_string()))?,
            );
        }
        let history = session
            .history
            .clone()
            .unwrap_or_else(benchmark::empty_history);
        let drifted = self.before.drifted(&after);
        let single_drift = benchmark::drift(self.before.single, after.single);
        let multi_drift = benchmark::drift(self.before.multi, after.multi);
        ctx.info(format!(
            "The runner signed {:.0} Ed25519 signatures per second on one core and {:.0} on all \
             before the case, {:.0} and {:.0} after.",
            self.before.single, self.before.multi, after.single, after.multi
        ));
        let product = product();
        let commit = std::env::var("GITHUB_SHA").unwrap_or_default();
        let recorded_at = chrono::Utc::now().to_rfc3339();
        self.add_scaling(session);
        let mut failed = Vec::new();
        let mut discarded_any = false;
        for (metric, value) in &self.values {
            let key = benchmark::key(&product, shape, &metric.name);
            let calibration = match metric.kind {
                Kind::Normalised(which) => Some((self.before.of(which) + after.of(which)) / 2.0),
                Kind::Absolute => None,
            };
            let discarded = drifted && matches!(metric.kind, Kind::Normalised(_));
            discarded_any |= discarded;
            let recorded: Vec<Recorded> = benchmark::recorded(&history, &key);
            let judgement = benchmark::judge(metric, *value, calibration, &recorded, discarded);
            let entry = benchmark::metric_entry(&key, &self.name, metric, *value, &judgement);
            let line = describe(&entry);
            if judgement.verdict.fails() {
                failed.push(line);
            } else {
                ctx.info(line);
            }
            session.metrics.push(entry);
            if judgement.verdict != Verdict::Discarded {
                session.entries.push(json!({
                    "key": key,
                    "value": value,
                    "calibration": calibration,
                    "commit": commit,
                    "recorded_at": recorded_at,
                }));
            }
        }
        if discarded_any {
            ctx.warn(format!(
                "The runner's speed moved during the case ({:.1}% on one core, {:.1}% on all): \
                 its normalised values are discarded, neither judged nor recorded.",
                single_drift * 100.0,
                multi_drift * 100.0
            ));
        }
        session.discarded |= discarded_any;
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

    /// The 100,000-ballot tally's time per ballot, held to the 10,000-ballot
    /// one's; the 10,000-ballot one becomes the reference.
    fn add_scaling(&mut self, session: &mut Session) {
        let Some(index) = self
            .values
            .iter()
            .position(|(metric, _)| metric.name == metrics::TALLY_PER_BALLOT)
        else {
            return;
        };
        let value = self.values[index].1;
        match self.profile {
            Profile::ScalingTally => session.scaling_reference = Some(value),
            Profile::FullTally => {
                self.values[index].0.rule = session
                    .scaling_reference
                    .map_or(Rule::ReportOnly, |reference| {
                        Rule::Limit(reference * SCALING_LIMIT)
                    });
            }
            Profile::CastLoad => {}
        }
    }

    /// Adds each sampled service's peak memory over the case, and fails the
    /// case on any OOM kill.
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
        let peaks = benchmark::memory_peaks(&samples, self.started_ms, ended_ms);
        if peaks.is_empty() {
            ctx.warn(format!(
                "No memory samples in {}: the run script samples them while the plurality lane runs.",
                path.display()
            ));
        }
        for (service, peak) in peaks {
            if peak.oom_kills > 0 {
                self.failures.push(format!(
                    "The kernel killed {} process(es) of {service} for lack of memory during the case",
                    peak.oom_kills
                ));
            }
            let limit = peak.limit.map(|bytes| bytes as f64 / MIB);
            let footprint = if DATABASES.contains(&service.as_str()) {
                Footprint::Cache
            } else {
                Footprint::Process
            };
            self.values.push((
                Metric::memory(&service, limit, footprint),
                peak.peak as f64 / MIB,
            ));
        }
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
        "discarded": session.discarded,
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

/// The metrics of a cast load.
pub fn load_metrics(outcome: &super::cast_load::Outcome) -> Vec<(Metric, f64)> {
    let multi = Kind::Normalised(benchmark::Calibration::MultiCore);
    vec![
        (
            Metric::new(
                metrics::CASTS_PER_SECOND,
                Unit::BallotsPerSecond,
                Direction::Higher,
                multi,
                benchmark::LOAD_RULE,
            ),
            outcome.casts_per_second,
        ),
        (
            Metric::new(
                metrics::CAST_P50,
                Unit::Milliseconds,
                Direction::Lower,
                multi,
                benchmark::LOAD_RULE,
            ),
            outcome.cast_p50_ms,
        ),
        (
            Metric::new(
                metrics::CAST_P99,
                Unit::Milliseconds,
                Direction::Lower,
                multi,
                benchmark::LOAD_RULE,
            ),
            outcome.cast_p99_ms,
        ),
        (
            Metric::new(
                metrics::LOGIN_P50,
                Unit::Milliseconds,
                Direction::Lower,
                multi,
                Rule::ReportOnly,
            ),
            outcome.login_p50_ms,
        ),
    ]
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

    #[test]
    fn profiles_name_what_they_measure() {
        assert_eq!(Profile::parse("full tally").unwrap(), Profile::FullTally);
        assert!(Profile::parse("everything").is_err());
        assert!(Profile::FullTally.measures(metrics::VOTER_IMPORT));
        assert!(Profile::FullTally.measures("bulletin_board_bytes_per_ballot"));
        assert!(!Profile::FullTally.measures(metrics::CASTS_PER_SECOND));
        assert!(Profile::CastLoad.measures("electoral_log_bytes_per_ballot"));
        assert!(!Profile::ScalingTally.measures(metrics::VOTER_IMPORT));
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
