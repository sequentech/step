// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Casting under load: a fixed number of virtual voters, each signing a voter
//! in and casting a ballot encrypted beforehand, one voter after another, for
//! a warm-up and then a measured window.
//!
//! Each journey is the voting portal's own cast path: the voter's
//! authorization-code login on the event realm, then `InsertCastVote` through
//! Hasura. Ballots are encrypted before the clock starts (`step-cli load
//! encrypt`, as the portal's batch path), so the driver's CPU does not limit
//! the rate. A cast counts in the window when it completes inside it.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value as Json;

use super::journeys::voting::Portal;
use super::py;
use super::settings::is_falsy;

/// The load's shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    /// Voters casting at the same time.
    pub concurrency: usize,
    /// Casts completed before this are not counted.
    pub warm_up: Duration,
    /// The counted window, after the warm-up.
    pub measured: Duration,
}

/// One voter's journey.
#[derive(Clone, Debug, PartialEq)]
pub struct Journey {
    /// When the cast completed, from the start of the load.
    pub finished: Duration,
    pub login: Duration,
    pub cast: Duration,
    /// Why the cast was not accepted.
    pub refused: Option<String>,
}

/// What a load measured.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    /// Accepted casts completed inside the measured window, per second.
    pub casts_per_second: f64,
    /// The latencies of the casts inside the window; `None` when none
    /// completed there, which measured nothing.
    pub cast_p50_ms: Option<f64>,
    pub cast_p99_ms: Option<f64>,
    pub login_p50_ms: Option<f64>,
    /// Accepted casts inside the window.
    pub counted: usize,
    /// Accepted casts in all, warm-up and stragglers included.
    pub accepted: usize,
    /// The refusals and errors, one line each.
    pub failures: Vec<String>,
    /// Whether the voters or ballots ran out before the window closed.
    pub exhausted: bool,
}

/// The `quantile` (0 to 1) of `values` by nearest rank; `None` for none.
pub fn quantile(values: &[f64], quantile: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = (quantile * sorted.len() as f64).ceil() as usize;
    Some(sorted[rank.clamp(1, sorted.len()) - 1])
}

/// Summarises the journeys of a load run with `plan`.
pub fn outcome(plan: &Plan, journeys: &[Journey], exhausted: bool) -> Outcome {
    let end = plan.warm_up + plan.measured;
    let counted: Vec<&Journey> = journeys
        .iter()
        .filter(|journey| journey.refused.is_none())
        .filter(|journey| journey.finished >= plan.warm_up && journey.finished < end)
        .collect();
    let milliseconds = |of: fn(&Journey) -> Duration| -> Vec<f64> {
        counted
            .iter()
            .map(|journey| of(journey).as_secs_f64() * 1000.0)
            .collect()
    };
    let casts = milliseconds(|journey| journey.cast);
    let logins = milliseconds(|journey| journey.login);
    Outcome {
        casts_per_second: counted.len() as f64 / plan.measured.as_secs_f64(),
        cast_p50_ms: quantile(&casts, 0.50),
        cast_p99_ms: quantile(&casts, 0.99),
        login_p50_ms: quantile(&logins, 0.50),
        counted: counted.len(),
        accepted: journeys
            .iter()
            .filter(|journey| journey.refused.is_none())
            .count(),
        failures: journeys
            .iter()
            .filter_map(|journey| journey.refused.clone())
            .collect(),
        exhausted,
    }
}

/// One journey: sign `voter` in and cast `ballot`.
fn journey(portal: &Portal, voter: &str, ballot: &Json, started: Instant) -> Journey {
    let begun = Instant::now();
    let token = portal.sign_in(voter);
    let login = begun.elapsed();
    let cast_started = Instant::now();
    let refused = match token {
        Err(failure) => Some(format!("{voter} could not sign in: {}", failure.message)),
        Ok(token) => match Portal::cast(&token, ballot) {
            Err(failure) => Some(format!("{voter}: {}", failure.message)),
            Ok((receipt, errors)) => {
                let refused = errors.as_ref().is_some_and(|errors| !is_falsy(errors));
                match receipt.filter(|receipt| !refused && !is_falsy(receipt)) {
                    Some(_) => None,
                    None => Some(format!(
                        "{voter}'s ballot was refused: {}",
                        errors.as_ref().map_or_else(|| "None".into(), py::str)
                    )),
                }
            }
        },
    };
    Journey {
        finished: started.elapsed(),
        login,
        cast: cast_started.elapsed(),
        refused,
    }
}

/// Runs the load: `plan.concurrency` voters at a time, each taking the next
/// unused voter and ballot, until the window closes. A voter starts no
/// journey after the window; the journeys in flight finish uncounted.
pub fn run(portal: &Portal, voters: &[String], ballots: &[Json], plan: &Plan) -> Outcome {
    let next = AtomicUsize::new(0);
    let journeys = Mutex::new(Vec::new());
    let exhausted = Mutex::new(false);
    let available = voters.len().min(ballots.len());
    let end = plan.warm_up + plan.measured;
    let started = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..plan.concurrency {
            scope.spawn(|| loop {
                if started.elapsed() >= end {
                    return;
                }
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= available {
                    if let Ok(mut flag) = exhausted.lock() {
                        *flag = true;
                    }
                    return;
                }
                let done = journey(portal, &voters[index], &ballots[index], started);
                if let Ok(mut all) = journeys.lock() {
                    all.push(done);
                }
            });
        }
    });
    let journeys = journeys.into_inner().unwrap_or_default();
    let exhausted = exhausted.into_inner().unwrap_or(true);
    outcome(plan, &journeys, exhausted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(finished_ms: u64, cast_ms: u64, refused: Option<&str>) -> Journey {
        Journey {
            finished: Duration::from_millis(finished_ms),
            login: Duration::from_millis(10),
            cast: Duration::from_millis(cast_ms),
            refused: refused.map(str::to_string),
        }
    }

    #[test]
    fn quantiles_take_the_nearest_rank() {
        let values: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(quantile(&values, 0.50), Some(50.0));
        assert_eq!(quantile(&values, 0.99), Some(99.0));
        assert_eq!(quantile(&[7.0], 0.99), Some(7.0));
        assert_eq!(quantile(&[], 0.5), None);
    }

    #[test]
    fn only_accepted_casts_inside_the_window_count() {
        let plan = Plan {
            concurrency: 2,
            warm_up: Duration::from_secs(1),
            measured: Duration::from_secs(2),
        };
        let journeys = [
            at(500, 100, None),
            at(1_000, 200, None),
            at(2_000, 300, None),
            at(2_500, 50, Some("refused")),
            at(3_000, 900, None),
        ];
        let measured = outcome(&plan, &journeys, false);
        assert_eq!(measured.counted, 2);
        assert_eq!(measured.accepted, 4);
        assert!((measured.casts_per_second - 1.0).abs() < 1e-9);
        assert_eq!(measured.cast_p50_ms, Some(200.0));
        assert_eq!(measured.cast_p99_ms, Some(300.0));
        assert_eq!(measured.failures, ["refused"]);
    }

    /// Review round 4: a window in which no cast completed reported a p50
    /// and a p99 of 0 ms, recorded as the fastest run ever.
    #[test]
    fn an_empty_window_has_no_latency() {
        let plan = Plan {
            concurrency: 1,
            warm_up: Duration::from_secs(1),
            measured: Duration::from_secs(2),
        };
        let measured = outcome(&plan, &[at(500, 100, None), at(4_000, 100, None)], false);
        assert_eq!(measured.counted, 0);
        assert_eq!(measured.accepted, 2);
        assert_eq!(measured.cast_p50_ms, None);
        assert_eq!(measured.cast_p99_ms, None);
        assert_eq!(measured.login_p50_ms, None);
    }
}
