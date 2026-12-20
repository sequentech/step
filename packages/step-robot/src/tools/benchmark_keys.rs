// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot benchmark-keys`: every benchmark key (`product/shape/metric`)
//! the plurality lane can record on this checkout's product, from the
//! benchmark cases of `scripts/e2e/robot/plurality.robot` (each case's
//! profile, electorate, areas and load give its shape) and the services
//! `.devcontainer/docker-compose-robot-benchmark.yml` limits (the full
//! tally's peak memory of each).
//!
//! With `--check KEYS` it fails, naming them, when any of the comma-separated
//! KEYS is none of those: the workflow checks a dispatch's
//! `accept_benchmark_keys` so before any work, rather than against the
//! recorded runs (a key whose case never recorded is still a key).
//!
//! ```text
//! step-robot benchmark-keys [--check KEYS]
//! ```

use std::collections::BTreeSet;

use anyhow::{Context as _, Result};
use clap::Parser;
use regex::Regex;

use crate::libraries::benchmark;
use crate::libraries::benchmark_case::{metrics, shape_of, Profile};
use crate::libraries::benchmark_storage::Store;

/// The plurality lane's suite, relative to the checkout.
pub const SUITE: &str = "scripts/e2e/robot/plurality.robot";
/// The benchmark overlay, relative to the checkout.
pub const OVERLAY: &str = ".devcontainer/docker-compose-robot-benchmark.yml";

#[derive(Parser, Debug)]
#[command(about = "The benchmark keys the plurality lane can record")]
struct Args {
    /// Comma-separated keys to check (blank ones ignored); fails naming any unknown.
    #[arg(long)]
    check: Option<String>,
}

/// The shapes of the suite's benchmark cases, each with its profile: a case
/// is a benchmark when a step says "this case is the PROFILE benchmark"; its
/// electorate and areas come from "with N eligible voters in A areas", and a
/// cast load's voters and seconds from "V voters at a time cast ballots for S
/// seconds".
pub fn shapes(suite: &str) -> Vec<(Profile, String)> {
    let mut shapes = Vec::new();
    let mut case: Vec<&str> = Vec::new();
    let mut in_cases = false;
    let profile_of = Regex::new(r"this case is the (.+?) benchmark").unwrap();
    let election = Regex::new(r"with (\d+) eligible voters in (\d+) areas").unwrap();
    let load_of = Regex::new(r"(\d+) voters at a time cast ballots for (\d+) seconds").unwrap();
    let mut flush = |case: &mut Vec<&str>| {
        let body = case.join("\n");
        case.clear();
        let Some(profile) = profile_of
            .captures(&body)
            .and_then(|found| Profile::parse(&found[1]).ok())
        else {
            return;
        };
        let numbers = |regex: &Regex| {
            let found = regex.captures(&body)?;
            Some((found[1].parse::<u64>().ok()?, found[2].parse::<u64>().ok()?))
        };
        let Some((electorate, areas)) = numbers(&election) else {
            return;
        };
        let load = if profile == Profile::CastLoad {
            let Some(load) = numbers(&load_of) else {
                return;
            };
            Some(load)
        } else {
            None
        };
        shapes.push((profile, shape_of(electorate, areas, load)));
    };
    for line in suite.lines() {
        if line.starts_with("***") {
            flush(&mut case);
            in_cases = line.contains("Test Cases");
            continue;
        }
        if !in_cases {
            continue;
        }
        if !line.is_empty() && !line.starts_with(char::is_whitespace) && !line.starts_with('#') {
            flush(&mut case);
        }
        case.push(line);
    }
    flush(&mut case);
    shapes
}

/// The services of `overlay` with a `mem_limit`, whose peak memory the full
/// tally judges.
pub fn limited_services(overlay: &str) -> Vec<String> {
    let mut limited = Vec::new();
    let mut service: Option<&str> = None;
    let mut in_services = false;
    for line in overlay.lines() {
        if !line.starts_with(' ') && !line.trim().is_empty() {
            in_services = line.trim_end() == "services:";
            service = None;
            continue;
        }
        if !in_services {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim();
        if indent == 2 && trimmed.ends_with(':') && !trimmed.starts_with('#') {
            service = Some(trimmed.trim_end_matches(':'));
        } else if trimmed.starts_with("mem_limit:") {
            if let Some(name) = service.take() {
                limited.push(name.to_string());
            }
        }
    }
    limited
}

/// Every key the lane can record on `product`.
pub fn known_keys(product: &str, suite: &str, overlay: &str) -> BTreeSet<String> {
    use metrics::*;
    let mut names: Vec<String> = [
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
        CASTS_PER_SECOND,
        CAST_P50,
        CAST_P99,
        LOGIN_P50,
        Store::BallotBox.metric(),
        Store::ElectoralLog.metric(),
        Store::BulletinBoard.metric(),
    ]
    .iter()
    .map(|name| (*name).to_string())
    .collect();
    names.extend(
        limited_services(overlay)
            .iter()
            .map(|service| benchmark::memory_metric(service)),
    );
    shapes(suite)
        .into_iter()
        .flat_map(|(profile, shape)| {
            names
                .iter()
                .filter(move |name| profile.measures(name))
                .map(move |name| benchmark::key(product, &shape, name))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The keys of the comma-separated `keys` that are not `known`.
pub fn unknown(keys: &str, known: &BTreeSet<String>) -> Vec<String> {
    keys.split(',')
        .map(str::trim)
        .filter(|key| !key.is_empty() && !known.contains(*key))
        .map(str::to_string)
        .collect()
}

/// Why the comma-separated `keys` a dispatch accepts cannot be accepted, or
/// `None`: a list naming no key (blank, or commas alone) accepts nothing,
/// and a key not `known` is mistyped.
pub fn check(keys: &str, known: &BTreeSet<String>, product: &str) -> Option<String> {
    if keys.split(',').all(|key| key.trim().is_empty()) {
        return Some(format!(
            "no keys: {keys:?} names no benchmark key of {product} to accept (a comma-separated \
             list of product/shape/metric keys; step-robot benchmark-keys lists them)."
        ));
    }
    let unknown = unknown(keys, known);
    (!unknown.is_empty()).then(|| {
        format!(
            "Not a benchmark key of {product}: {}. The keys are (step-robot benchmark-keys):\n{}",
            unknown.join(", "),
            known.iter().cloned().collect::<Vec<_>>().join("\n")
        )
    })
}

/// The tool's entry point.
///
/// # Errors
/// An unreadable suite or overlay, or no product.
pub fn run(args: &[String]) -> Result<u8> {
    let args = match Args::try_parse_from(
        std::iter::once("step-robot benchmark-keys".to_string()).chain(args.iter().cloned()),
    ) {
        Ok(args) => args,
        Err(error) => {
            let _ = error.print();
            return Ok(if error.use_stderr() { 2 } else { 0 });
        }
    };
    let root = super::root();
    let read = |relative: &str| {
        std::fs::read_to_string(root.join(relative)).with_context(|| format!("reading {relative}"))
    };
    let product = crate::libraries::product::product_of(&root)
        .map_err(|error| anyhow::anyhow!(error.message))?;
    let known = known_keys(&product, &read(SUITE)?, &read(OVERLAY)?);
    if known.is_empty() {
        anyhow::bail!("{SUITE} has no benchmark case");
    }
    let Some(keys) = args.check else {
        for key in &known {
            println!("{key}");
        }
        return Ok(0);
    };
    match check(&keys, &known, &product) {
        None => Ok(0),
        Some(why) => {
            eprintln!("{why}");
            Ok(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review round 11 (4): accepted keys were checked against the recorded runs, after the
    /// first case: a key whose case never recorded was rejected as mistyped. They are checked
    /// against the keys the lane can record, before any work.
    #[test]
    fn the_keys_come_from_the_suite_and_the_overlay() {
        let root = super::super::root();
        let read = |relative: &str| std::fs::read_to_string(root.join(relative)).unwrap();
        let product = crate::libraries::product::product_of(&root).unwrap();
        let known = known_keys(&product, &read(SUITE), &read(OVERLAY));
        let key = |shape: &str, metric: &str| benchmark::key(&product, shape, metric);
        for expected in [
            key("6000x2-8voters-60s", metrics::CASTS_PER_SECOND),
            key("6000x2-8voters-60s", Store::BallotBox.metric()),
            key("10000x10", metrics::TALLY),
            key("10000x10", metrics::TALLY_PER_BALLOT),
            key("100000x10", metrics::TALLY),
            key("100000x10", metrics::TALLY_MARGINAL),
            key("100000x10", metrics::MIXING),
            key("100000x10", "peak_memory_windmill"),
            key("100000x10", "peak_memory_trustee1"),
        ] {
            assert!(known.contains(&expected), "{expected} in {known:?}");
        }
        for mistyped in [
            key("10000x10", "tally_secs"),
            key("10000x10", metrics::TALLY_MARGINAL),
            key("100000x1", metrics::TALLY),
            key("100000x10", "peak_memory_driver"),
            benchmark::key("other", "10000x10", metrics::TALLY),
        ] {
            assert!(!known.contains(&mistyped), "{mistyped}");
        }
        let keys = format!(
            " {} ,,{}",
            key("10000x10", metrics::TALLY),
            key("10000x10", "tally_secs")
        );
        assert_eq!(unknown(&keys, &known), [key("10000x10", "tally_secs")]);
        assert!(check(&keys, &known, "ovcs")
            .is_some_and(|why| why.starts_with("Not a benchmark key of ovcs: ")));
        assert_eq!(
            check(&key("10000x10", metrics::TALLY), &known, "ovcs"),
            None
        );
        // Review round 12 (nit): a list naming no key passed the check and accepted nothing.
        for blank in ["", " ", ",", " , ,"] {
            assert!(
                check(blank, &known, "ovcs").is_some_and(|why| why.starts_with("no keys: ")),
                "{blank:?}"
            );
        }
    }

    #[test]
    fn a_case_without_a_profile_is_no_benchmark() {
        let suite = "*** Test Cases ***\nA\n    Given a two-seat plurality-at-large election with \
                     5 eligible voters in 1 areas\nB\n    Given this case is the scaling tally \
                     benchmark\n    And a two-seat plurality-at-large election with 10 eligible \
                     voters in 2 areas\n";
        assert_eq!(shapes(suite), [(Profile::ScalingTally, "10x2".to_string())]);
        let overlay = "services:\n  windmill:\n    image: x\n    mem_limit: 1g\n  driver:\n    \
                       image: y\nvolumes:\n  data:\n    mem_limit: 1g\n";
        assert_eq!(limited_services(overlay), ["windmill"]);
    }
}
