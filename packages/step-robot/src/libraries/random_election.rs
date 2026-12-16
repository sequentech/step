// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `RandomElections`: seeded random elections counted by the product and by
//! an independent reference count.
//!
//! A seed draws a whole election ([`generate`]): its configuration from the
//! planning model, then areas, contests, candidates, ballots and paper sheets.
//! [`reference`] counts it from the election alone; the core lane counts it
//! with `battery_rules` and velvet ([`core`]), the stack lane with a whole
//! election ([`stack`]). The two counts must agree ([`check::differences`])
//! and the product's must keep the invariants of any count
//! ([`check::invariants`]). A failing election is shrunk ([`shrink`]) and
//! recorded with the command that replays it ([`report`]).
//!
//! The seeds: `RANDOM_SEED` (the battery's seed, 1 by default and the run id
//! at night), the fixed seeds and the regression seeds of
//! `scripts/e2e/robot/battery/tally/random-seeds.json`, and at night
//! `RANDOM_EXTRA_SEEDS` more derived from `RANDOM_SEED`.

pub mod check;
pub mod core;
pub mod document;
pub mod generate;
pub mod model;
pub mod reference;
pub mod report;
pub mod shrink;
pub mod stack;

use std::path::PathBuf;
use std::time::Instant;

use serde::Deserialize;

use self::check::Scope as CheckScope;
use self::generate::Plan;
use self::model::Election;
use self::reference::Count;
use self::report::Lane;
use crate::exec::Ctx;
use crate::libraries::fixtures::repository_root;
use crate::libraries::py::assertion;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

/// The regression seed list, from the checkout.
pub const SEEDS_FILE: &str = "scripts/e2e/robot/battery/tally/random-seeds.json";
/// The voting portal the import documents name.
const PORTAL_URL: &str = "http://127.0.0.1:3000";
/// Elections a failing seed may be shrunk through.
const SHRINK_BUDGET: usize = 250;
/// Failing seeds shrunk in one case; the rest are recorded as drawn.
const SHRINK_SEEDS: usize = 3;

/// `random-seeds.json`.
#[derive(Clone, Debug, Deserialize)]
pub struct SeedList {
    /// The format's version.
    pub version: u32,
    /// Seeds 1 to this one run on every pull request.
    pub fixed: u64,
    /// Seeds that once failed; they always run.
    pub regression: Vec<RegressionSeed>,
}

/// A seed that once failed.
#[derive(Clone, Debug, Deserialize)]
pub struct RegressionSeed {
    /// The seed.
    pub seed: u64,
    /// What it found.
    pub note: String,
}

impl SeedList {
    /// The checkout's list.
    ///
    /// # Errors
    /// When it cannot be read.
    pub fn load() -> Result<Self, String> {
        let path = repository_root().join(SEEDS_FILE);
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("reading {}: {error}", path.display()))?;
        serde_json::from_str(&text).map_err(|error| format!("parsing {}: {error}", path.display()))
    }

    /// Every seed it lists, fixed ones first, without repeats.
    pub fn seeds(&self) -> Vec<u64> {
        let mut seeds: Vec<u64> = (1..=self.fixed).collect();
        for entry in &self.regression {
            if !seeds.contains(&entry.seed) {
                seeds.push(entry.seed);
            }
        }
        seeds
    }
}

/// A seed from a Robot value: a non-negative whole number.
///
/// # Errors
/// Anything else.
pub fn seed_of(value: &Value) -> Result<u64, Failure> {
    let text = value.to_robot_string();
    text.trim().parse().map_err(|_| {
        assertion(format!(
            "A random election seed is a non-negative integer, not {text:?}"
        ))
    })
}

/// What one election's check found.
#[derive(Clone, Debug)]
pub struct Verdict {
    /// The reference count.
    pub expected: Count,
    /// The product's count, when it counted.
    pub actual: Option<Count>,
    /// Differences and broken invariants; empty when the election passed.
    pub problems: Vec<String>,
}

impl Verdict {
    /// The product could not count.
    pub fn crashed(&self) -> bool {
        self.actual.is_none() && !self.problems.is_empty()
    }
}

/// Checks one election on the core lane.
///
/// # Errors
/// When a working directory cannot be made.
pub fn check_core(
    ctx: &mut Ctx<'_>,
    tools: &core::Tools,
    election: &Election,
) -> Result<Verdict, String> {
    let expected = reference::count(election);
    let document = document::build(election, PORTAL_URL, &format!("random-{}", election.seed))?;
    let dir = tempfile::Builder::new()
        .prefix("random-election-")
        .tempdir()
        .map_err(|error| format!("creating a working directory: {error}"))?;
    match core::count(ctx, tools, election, &document, dir.path()) {
        Ok(counted) => {
            let mut problems =
                check::differences(election, &expected, &counted.count, CheckScope::Core);
            problems.extend(check::invariants(
                election,
                &counted.count,
                counted.accepted,
                CheckScope::Core,
            ));
            Ok(Verdict {
                expected,
                actual: Some(counted.count),
                problems,
            })
        }
        Err(error) => Ok(Verdict {
            expected,
            actual: None,
            problems: vec![format!("the product could not count the election: {error}")],
        }),
    }
}

/// One failing seed, as the case reports it.
struct Failed {
    seed: u64,
    summary: String,
}

#[derive(Default)]
struct RandomElections {
    seeds: Vec<u64>,
    failed: Vec<Failed>,
    counted: usize,
    ballots: usize,
}

impl Library for RandomElections {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn on(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut RandomElections, &mut Ctx<'_>) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<RandomElections>(|me, ctx| f(me, ctx).map(|()| Value::None))
}

fn add_seeds(me: &mut RandomElections, seeds: impl IntoIterator<Item = u64>) {
    for seed in seeds {
        if !me.seeds.contains(&seed) {
            me.seeds.push(seed);
        }
    }
}

fn kw_listed(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let list = SeedList::load().map_err(assertion)?;
        add_seeds(me, list.seeds());
        ctx.info(format!(
            "Seeds 1 to {} and {} regression seeds of {SEEDS_FILE}.",
            list.fixed,
            list.regression.len()
        ));
        Ok(())
    })
}

fn kw_derived(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let count = seed_of(args.get("count")?)?;
    let seed = seed_of(args.get("seed")?)?;
    on(ctx, |me, ctx| {
        let derived = generate::derived_seeds(seed, usize::try_from(count).unwrap_or(usize::MAX));
        if !derived.is_empty() {
            ctx.info(format!("{count} seeds derived from {seed}: {derived:?}"));
        }
        add_seeds(me, derived);
        Ok(())
    })
}

fn kw_one(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let seed = seed_of(args.get("seed")?)?;
    on(ctx, |me, _| {
        add_seeds(me, [seed]);
        Ok(())
    })
}

fn kw_count(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let product = crate::libraries::product::product()?;
        let plan = Plan::load(&repository_root(), &product).map_err(assertion)?;
        let tools = core::Tools::find().map_err(assertion)?;
        let started = Instant::now();
        let test = ctx.test_name().unwrap_or_default();
        for seed in me.seeds.clone() {
            ctx.check_timeout()?;
            let election = generate::generate(&plan, seed, &product).map_err(assertion)?;
            me.counted += 1;
            me.ballots += election.ballots.len();
            let verdict = check_core(ctx, &tools, &election).map_err(assertion)?;
            if verdict.problems.is_empty() {
                continue;
            }
            let shrink_this = me.failed.len() < SHRINK_SEEDS;
            let record = record_failure(
                ctx,
                &tools,
                &election,
                verdict,
                &product,
                &test,
                shrink_this,
            )?;
            me.failed.push(Failed {
                seed,
                summary: record,
            });
        }
        ctx.info(format!(
            "Counted {} random elections ({} ballots) in {:.1}s on {product}; {} failed.",
            me.counted,
            me.ballots,
            started.elapsed().as_secs_f64(),
            me.failed.len()
        ));
        Ok(())
    })
}

/// Shrinks a failing election, writes its record and returns the failure's summary.
fn record_failure(
    ctx: &mut Ctx<'_>,
    tools: &core::Tools,
    election: &Election,
    verdict: Verdict,
    product: &str,
    test: &str,
    shrink_it: bool,
) -> Result<String, Failure> {
    let crashed = verdict.crashed();
    let (smallest, verdict) = if shrink_it {
        let mut last = verdict.clone();
        let shrunk = shrink::shrink(election, SHRINK_BUDGET, |candidate| {
            let found = check_core(ctx, tools, candidate)?;
            let fails = !found.problems.is_empty() && found.crashed() == crashed;
            if fails {
                last = found;
            }
            Ok(fails)
        })
        .map_err(assertion)?;
        ctx.info(format!(
            "Seed {}: shrunk through {} elections.",
            election.seed, shrunk.attempts
        ));
        (shrunk.election, last)
    } else {
        (election.clone(), verdict)
    };
    let size = shrink::Size::of(election);
    let path = report::write(
        ctx.output_dir(),
        &report::Record {
            lane: Lane::Core,
            test,
            product,
            election: &smallest,
            expected: &verdict.expected,
            actual: verdict.actual.as_ref(),
            problems: &verdict.problems,
            shrunk_from: &size,
        },
    )
    .map_err(assertion)?;
    Ok(format!(
        "Seed {} ({} ballots, {} after shrinking): {}\n  Record: {}\n  {}",
        election.seed,
        size.ballots,
        smallest.ballots.len(),
        verdict
            .problems
            .iter()
            .take(8)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n    "),
        PathBuf::from(report::FOLDER)
            .join(path.file_name().unwrap_or_default())
            .display(),
        report::replay_lines(Lane::Core, election.seed, product)
    ))
}

fn kw_all_match(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, _| {
        if me.counted == 0 {
            return Err(assertion("No random election was counted"));
        }
        if me.failed.is_empty() {
            return Ok(());
        }
        let seeds: Vec<String> = me
            .failed
            .iter()
            .map(|failed| failed.seed.to_string())
            .collect();
        let details: Vec<&str> = me
            .failed
            .iter()
            .map(|failed| failed.summary.as_str())
            .collect();
        Err(assertion(format!(
            "{} of {} random elections differ from the reference or break an invariant (seeds {}):\n{}",
            me.failed.len(),
            me.counted,
            seeds.join(", "),
            details.join("\n")
        )))
    })
}

/// The `RandomElections` library.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "RandomElections".into(),
        scope: Scope::Test,
        create: || Box::new(RandomElections::default()),
        keywords: vec![
            KeywordDef::native(
                "the random elections of the fixed and regression seeds",
                &[],
                kw_listed,
            ),
            KeywordDef::native("${count} more seeds derived from ${seed}", &[], kw_derived),
            KeywordDef::native("the random election of seed ${seed}", &[], kw_one),
            KeywordDef::native("velvet counts each election", &[], kw_count),
            KeywordDef::native(
                "every count matches the reference and keeps the invariants",
                &[],
                kw_all_match,
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checked_in_list_runs_two_hundred_fixed_seeds_and_every_regression_seed() {
        let list = SeedList::load().expect("random-seeds.json");
        assert_eq!(list.version, 1);
        assert_eq!(list.fixed, 200);
        let seeds = list.seeds();
        for entry in &list.regression {
            assert!(seeds.contains(&entry.seed));
            assert!(!entry.note.trim().is_empty());
        }
    }
}
