// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The tally benchmark: how long a tally took, measured against the tallies
//! the base branch recorded.
//!
//! Runners differ in speed, so every run also measures the runner: Ed25519
//! signatures per second on one core ([`calibrate`]). A run's *work* is its
//! tally time multiplied by that rate, which is about the same on any runner
//! for the same code. A tally fails when its work exceeds the median work of
//! the recorded runs by more than the tolerance: 10%, or the spread of the
//! recorded runs when that is wider, so a noisy baseline cannot fail a run
//! that is as fast as the runs it was recorded from. The spread counts up to
//! 20%, so one slow recorded run cannot hide a large slowdown.

use std::path::Path;
use std::time::Instant;

use serde_json::{json, Value as Json};

/// The least slowdown that fails a tally.
pub const TOLERANCE: f64 = 0.10;
/// The most a noisy baseline widens the tolerance to.
pub const MAX_TOLERANCE: f64 = 0.20;
/// How many recorded runs a baseline keeps.
pub const KEPT_RUNS: usize = 5;
/// How long each calibration round signs for.
const ROUND_SECONDS: f64 = 1.0;
/// Calibration rounds; the median counts.
const ROUNDS: usize = 5;

/// One timed tally.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// Seconds from starting the tally to its success.
    pub seconds: f64,
    /// Ed25519 signatures per second on one core of the runner.
    pub calibration: f64,
}

impl Run {
    /// The runner-independent work of this tally.
    pub fn work(&self) -> f64 {
        self.seconds * self.calibration
    }
}

/// The verdict on a tally.
#[derive(Debug, PartialEq)]
pub enum Verdict {
    /// No recorded run of this benchmark yet.
    NoBaseline,
    /// Within the allowance.
    Within { allowed: f64, tolerance: f64 },
    /// Slower than the allowance.
    Slower { allowed: f64, tolerance: f64 },
}

/// Ed25519 signatures per second on one core: the median of [`ROUNDS`] rounds.
pub fn calibrate() -> f64 {
    let pair = ring::signature::Ed25519KeyPair::from_seed_unchecked(&[7; 32])
        .expect("a 32-byte seed is a valid Ed25519 seed");
    let mut rates: Vec<f64> = (0..ROUNDS)
        .map(|_| {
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
            signed as f64 / start.elapsed().as_secs_f64()
        })
        .collect();
    median(&mut rates)
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    }
}

/// Judges `run` against the recorded runs.
pub fn judge(run: &Run, recorded: &[Run]) -> Verdict {
    if recorded.is_empty() {
        return Verdict::NoBaseline;
    }
    let mut works: Vec<f64> = recorded.iter().map(Run::work).collect();
    let typical = median(&mut works);
    let spread = works[works.len() - 1] / works[0] - 1.0;
    let tolerance = TOLERANCE.max(spread.min(MAX_TOLERANCE));
    let allowed = typical / run.calibration * (1.0 + tolerance);
    if run.seconds > allowed {
        Verdict::Slower { allowed, tolerance }
    } else {
        Verdict::Within { allowed, tolerance }
    }
}

/// The benchmark a run belongs to: runs of other benchmarks are not compared.
pub fn key(product: &str, electorate: i64, areas: usize, ballots: i64) -> Json {
    json!({"product": product, "electorate": electorate, "areas": areas, "ballots": ballots})
}

/// The recorded runs of `benchmark` in a history document
/// (`{"runs": [{"benchmark": ..., "seconds": ..., "calibration": ...}, ...]}`).
pub fn recorded(history: &Json, benchmark: &Json) -> Vec<Run> {
    history["runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["benchmark"] == *benchmark)
        .filter_map(|entry| {
            Some(Run {
                seconds: entry["seconds"].as_f64()?,
                calibration: entry["calibration"].as_f64()?,
            })
        })
        .filter(|run| run.seconds > 0.0 && run.calibration > 0.0)
        .collect()
}

/// `history` with `entry` appended, keeping the last [`KEPT_RUNS`] runs of its
/// benchmark and every run of other benchmarks.
pub fn with_run(history: &Json, entry: Json) -> Json {
    let benchmark = entry["benchmark"].clone();
    let mut runs: Vec<Json> = history["runs"].as_array().cloned().unwrap_or_default();
    runs.push(entry);
    let same = runs
        .iter()
        .filter(|run| run["benchmark"] == benchmark)
        .count();
    let mut skip = same.saturating_sub(KEPT_RUNS);
    runs.retain(|run| {
        if skip > 0 && run["benchmark"] == benchmark {
            skip -= 1;
            false
        } else {
            true
        }
    });
    json!({"runs": runs})
}

/// The history document at `path`; an empty history when there is none.
///
/// # Errors
/// When the file exists but is not a history document.
pub fn read_history(path: Option<&Path>) -> anyhow::Result<Json> {
    let Some(path) = path.filter(|path| path.is_file()) else {
        return Ok(json!({"runs": []}));
    };
    let history: Json = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    if !history["runs"].is_array() {
        anyhow::bail!("{} has no list of runs", path.display());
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

#[cfg(test)]
mod tests {
    use super::*;

    fn run(seconds: f64, calibration: f64) -> Run {
        Run {
            seconds,
            calibration,
        }
    }

    #[test]
    fn a_first_run_has_no_baseline() {
        assert_eq!(judge(&run(100.0, 1000.0), &[]), Verdict::NoBaseline);
    }

    #[test]
    fn a_tally_ten_percent_slower_on_the_same_runner_passes_and_eleven_fails() {
        let recorded = [run(100.0, 1000.0)];
        assert!(matches!(
            judge(&run(110.0, 1000.0), &recorded),
            Verdict::Within { .. }
        ));
        assert!(matches!(
            judge(&run(111.0, 1000.0), &recorded),
            Verdict::Slower { .. }
        ));
    }

    #[test]
    fn a_slower_runner_is_allowed_proportionally_more_time() {
        // Half the signatures per second: twice the time is the same work.
        let recorded = [run(100.0, 1000.0)];
        assert!(matches!(
            judge(&run(200.0, 500.0), &recorded),
            Verdict::Within { .. }
        ));
        assert!(matches!(
            judge(&run(230.0, 500.0), &recorded),
            Verdict::Slower { .. }
        ));
    }

    #[test]
    fn a_noisy_baseline_widens_the_tolerance_to_its_spread() {
        let recorded = [run(100.0, 1000.0), run(115.0, 1000.0), run(110.0, 1000.0)];
        let Verdict::Within { allowed, tolerance } = judge(&run(125.0, 1000.0), &recorded) else {
            panic!("within the spread");
        };
        assert!((tolerance - 0.15).abs() < 1e-9);
        assert!((allowed - 126.5).abs() < 1e-9);
    }

    #[test]
    fn one_slow_recorded_run_widens_the_tolerance_to_twenty_percent_at_most() {
        let recorded = [run(100.0, 1000.0), run(150.0, 1000.0), run(110.0, 1000.0)];
        let Verdict::Slower { allowed, tolerance } = judge(&run(140.0, 1000.0), &recorded) else {
            panic!("slower than the capped tolerance allows");
        };
        assert!((tolerance - MAX_TOLERANCE).abs() < 1e-9);
        assert!((allowed - 132.0).abs() < 1e-9);
    }

    #[test]
    fn only_runs_of_the_same_benchmark_count() {
        let ours = key("ovcs", 100_000, 10, 100_000);
        let theirs = key("release-10.1", 100_000, 10, 100_000);
        let history = json!({"runs": [
            {"benchmark": theirs, "seconds": 50.0, "calibration": 1000.0},
            {"benchmark": ours, "seconds": 100.0, "calibration": 1000.0},
            {"benchmark": ours, "seconds": 0.0, "calibration": 1000.0},
        ]});
        assert_eq!(recorded(&history, &ours), [run(100.0, 1000.0)]);
    }

    #[test]
    fn the_history_keeps_the_last_five_runs_of_a_benchmark() {
        let ours = key("ovcs", 100_000, 10, 100_000);
        let other = key("release-10.1", 100_000, 10, 100_000);
        let mut history =
            json!({"runs": [{"benchmark": other, "seconds": 1.0, "calibration": 1.0}]});
        for seconds in 1..=7 {
            history = with_run(
                &history,
                json!({"benchmark": ours, "seconds": f64::from(seconds), "calibration": 1.0}),
            );
        }
        let kept: Vec<f64> = recorded(&history, &ours)
            .iter()
            .map(|run| run.seconds)
            .collect();
        assert_eq!(kept, [3.0, 4.0, 5.0, 6.0, 7.0]);
        assert_eq!(recorded(&history, &other).len(), 1);
    }

    #[test]
    fn a_missing_history_file_is_an_empty_history() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("none.json");
        assert_eq!(read_history(Some(&path)).unwrap(), json!({"runs": []}));
        assert_eq!(read_history(None).unwrap(), json!({"runs": []}));
        std::fs::write(&path, "{\"runs\": 3}").unwrap();
        assert!(read_history(Some(&path)).is_err());
    }

    #[test]
    fn calibration_measures_a_positive_rate() {
        assert!(calibrate() > 0.0);
    }
}
