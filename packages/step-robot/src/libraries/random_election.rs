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
pub mod lot;
pub mod model;
pub mod reference;
pub mod report;
pub mod shrink;
pub mod stack;

use std::path::PathBuf;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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

/// The seed list, from the checkout.
pub const SEEDS_FILE: &str = "scripts/e2e/robot/battery/tally/random-seeds.json";
/// The fingerprints of the fixed seeds' elections, from the checkout.
pub const FINGERPRINTS_FILE: &str = "scripts/e2e/robot/battery/tally/random-fingerprints.json";
/// The folder of the pinned elections, from the checkout.
pub const PINNED_FOLDER: &str = "scripts/e2e/robot/battery/tally/random-elections";
/// The command that rewrites [`FINGERPRINTS_FILE`].
pub const REFRESH: &str = "step-robot random-elections fingerprints --write";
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
    /// Elections pinned to reach what the fixed seeds rarely draw; they
    /// always run.
    #[serde(default)]
    pub pinned: Vec<PinnedElection>,
    /// Elections that once failed; they always run.
    pub regression: Vec<PinnedElection>,
    /// Elections the stack lane runs on every pull request, beside the
    /// run's seed (which is 1 there, a plurality election).
    #[serde(default)]
    pub stack: Vec<PinnedElection>,
}

/// An election kept as drawn (or written by hand), replayed from its file
/// whatever the generator draws today.
#[derive(Clone, Debug, Deserialize)]
pub struct PinnedElection {
    /// The seed that drew it, when one did (informational: the file is the
    /// election).
    #[serde(default)]
    pub seed: Option<u64>,
    /// Its file, under [`PINNED_FOLDER`].
    pub election: String,
    /// What it reaches or found.
    pub note: String,
}

impl PinnedElection {
    /// The pinned election, from the checkout.
    ///
    /// # Errors
    /// When its file cannot be read or is not a well formed election.
    pub fn load(&self) -> Result<Election, String> {
        let path = repository_root().join(PINNED_FOLDER).join(&self.election);
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("reading {}: {error}", path.display()))?;
        let election: Election = serde_json::from_str(&text)
            .map_err(|error| format!("parsing {}: {error}", path.display()))?;
        let problems = election.problems();
        if !problems.is_empty() {
            return Err(format!("{} is malformed: {problems:?}", path.display()));
        }
        Ok(election)
    }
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

    /// The fixed seeds.
    pub fn seeds(&self) -> Vec<u64> {
        (1..=self.fixed).collect()
    }

    /// Every pinned and regression election, pinned ones first.
    pub fn elections(&self) -> impl Iterator<Item = &PinnedElection> {
        self.pinned.iter().chain(&self.regression)
    }
}

/// `random-fingerprints.json`: per product line, the fingerprint of each
/// fixed seed's election, seed 1 first. A change to the generator or the
/// planning model that alters what a fixed seed draws changes its
/// fingerprint, and the case fails until the file is refreshed on purpose.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprints {
    /// The format's version.
    pub version: u32,
    /// Product line to fingerprints.
    pub products: BTreeMap<String, Vec<String>>,
}

impl Fingerprints {
    /// The checkout's fingerprints.
    ///
    /// # Errors
    /// When the file cannot be read.
    pub fn load() -> Result<Self, String> {
        let path = repository_root().join(FINGERPRINTS_FILE);
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("reading {}: {error}", path.display()))?;
        serde_json::from_str(&text).map_err(|error| format!("parsing {}: {error}", path.display()))
    }

    /// The recorded fingerprint of `seed`'s election on `product`.
    pub fn of(&self, product: &str, seed: u64) -> Option<&str> {
        let index = usize::try_from(seed.checked_sub(1)?).ok()?;
        self.products.get(product)?.get(index).map(String::as_str)
    }
}

/// The fingerprint of an election: the first 16 hex digits of the SHA-256 of
/// its JSON.
pub fn fingerprint(election: &Election) -> String {
    use sha2::{Digest, Sha256};
    let text = serde_json::to_string(election).unwrap_or_default();
    hex::encode(Sha256::digest(text.as_bytes()))
        .chars()
        .take(16)
        .collect()
}

/// The fixed seeds whose election no longer has its recorded fingerprint,
/// as one message, or `None` when every one matches.
pub fn changed_draws(
    fingerprints: &Fingerprints,
    product: &str,
    drawn: &[(u64, String)],
) -> Option<String> {
    let changed: Vec<u64> = drawn
        .iter()
        .filter(|(seed, found)| fingerprints.of(product, *seed) != Some(found.as_str()))
        .map(|(seed, _)| *seed)
        .collect();
    if changed.is_empty() {
        return None;
    }
    let shown: Vec<String> = changed.iter().take(12).map(u64::to_string).collect();
    Some(format!(
        "{} of {} fixed seeds draw a different election on {product} than {FINGERPRINTS_FILE} records \
         (seeds {}{}): the generator or the planning model changed what they draw, so they no longer \
         test what they tested. If the change is intended, run `{REFRESH}` and commit the file; pin \
         any election that must keep being tested under {PINNED_FOLDER} first.",
        changed.len(),
        drawn.len(),
        shown.join(", "),
        if changed.len() > shown.len() { ", ..." } else { "" }
    ))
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
            let mut problems = check::differences(&expected, &counted.count, CheckScope::Core);
            problems.extend(counted.lots.iter().cloned());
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

/// One failing election, as the case reports it.
struct Failed {
    label: String,
    summary: String,
}

/// Where an election to count comes from.
#[derive(Clone, Debug)]
enum Source {
    /// A seed, drawn now; fixed seeds are checked against their fingerprint.
    Seed { seed: u64, fixed: bool },
    /// A pinned election, from its file.
    Pinned(PinnedElection),
}

impl Source {
    fn label(&self) -> String {
        match self {
            Self::Seed { seed, .. } => format!("seed {seed}"),
            Self::Pinned(pinned) => format!("pinned {}", pinned.election),
        }
    }
}

#[derive(Default)]
struct RandomElections {
    sources: Vec<Source>,
    failed: Vec<Failed>,
    counted: usize,
    ballots: usize,
    /// A fixed seed's draw no longer matches its fingerprint.
    changed: Option<String>,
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

fn add_seeds(me: &mut RandomElections, seeds: impl IntoIterator<Item = u64>, fixed: bool) {
    for seed in seeds {
        let known = me
            .sources
            .iter()
            .any(|source| matches!(source, Source::Seed { seed: known, .. } if *known == seed));
        if !known {
            me.sources.push(Source::Seed { seed, fixed });
        }
    }
}

fn kw_listed(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, ctx| {
        let list = SeedList::load().map_err(assertion)?;
        add_seeds(me, list.seeds(), true);
        for pinned in list.elections() {
            me.sources.push(Source::Pinned(pinned.clone()));
        }
        ctx.info(format!(
            "Seeds 1 to {}, {} pinned and {} regression elections of {SEEDS_FILE}.",
            list.fixed,
            list.pinned.len(),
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
        add_seeds(me, derived, false);
        Ok(())
    })
}

fn kw_one(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let seed = seed_of(args.get("seed")?)?;
    on(ctx, |me, _| {
        add_seeds(me, [seed], false);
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
        let mut drawn_fixed = Vec::new();
        for source in me.sources.clone() {
            ctx.check_timeout()?;
            let election = match &source {
                Source::Seed { seed, fixed } => {
                    let election = generate::generate(&plan, *seed, &product).map_err(assertion)?;
                    if *fixed {
                        drawn_fixed.push((*seed, fingerprint(&election)));
                    }
                    election
                }
                Source::Pinned(pinned) => pinned.load().map_err(assertion)?,
            };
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
                &source,
                verdict,
                &product,
                &test,
                shrink_this,
            )?;
            me.failed.push(Failed {
                label: source.label(),
                summary: record,
            });
        }
        if !drawn_fixed.is_empty() {
            let fingerprints = Fingerprints::load().map_err(assertion)?;
            me.changed = changed_draws(&fingerprints, &product, &drawn_fixed);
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
#[allow(clippy::too_many_arguments)]
fn record_failure(
    ctx: &mut Ctx<'_>,
    tools: &core::Tools,
    election: &Election,
    source: &Source,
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
            "{}: shrunk through {} elections.",
            source.label(),
            shrunk.attempts
        ));
        (shrunk.election, last)
    } else {
        (election.clone(), verdict)
    };
    let size = shrink::Size::of(election);
    let name = match source {
        Source::Seed { seed, .. } => seed.to_string(),
        Source::Pinned(pinned) => format!(
            "pinned-{}",
            pinned.election.trim_end_matches(".json").replace('/', "-")
        ),
    };
    let path = report::write(
        ctx.output_dir(),
        &name,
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
    let replay = match source {
        Source::Seed { seed, .. } => report::replay_lines(Lane::Core, *seed, product),
        Source::Pinned(pinned) => report::replay_pinned(&pinned.election, product),
    };
    Ok(format!(
        "{} ({} ballots, {} after shrinking): {}\n  Record: {}\n  {}",
        source.label(),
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
        replay
    ))
}

fn kw_all_match(ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    on(ctx, |me, _| {
        if me.counted == 0 {
            return Err(assertion("No random election was counted"));
        }
        let mut message = Vec::new();
        if !me.failed.is_empty() {
            let labels: Vec<&str> = me
                .failed
                .iter()
                .map(|failed| failed.label.as_str())
                .collect();
            let details: Vec<&str> = me
                .failed
                .iter()
                .map(|failed| failed.summary.as_str())
                .collect();
            message.push(format!(
                "{} of {} random elections differ from the reference or break an invariant ({}):\n{}",
                me.failed.len(),
                me.counted,
                labels.join(", "),
                details.join("\n")
            ));
        }
        if let Some(changed) = &me.changed {
            message.push(changed.clone());
        }
        if message.is_empty() {
            Ok(())
        } else {
            Err(assertion(message.join("\n")))
        }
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
                "the random elections of the fixed seeds and the pinned elections",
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
    fn the_checked_in_list_runs_two_hundred_fixed_seeds_and_every_pinned_election() {
        let list = SeedList::load().expect("random-seeds.json");
        assert_eq!(list.version, 2);
        assert_eq!(list.fixed, 200);
        assert_eq!(list.seeds().len(), 200);
        assert!(!list.stack.is_empty());
        for entry in list.elections().chain(&list.stack) {
            assert!(!entry.note.trim().is_empty(), "{}", entry.election);
            let election = entry.load().expect("a pinned election");
            if let Some(seed) = entry.seed {
                assert_eq!(election.seed, seed, "{}", entry.election);
            }
            let license = repository_root()
                .join(PINNED_FOLDER)
                .join(format!("{}.license", entry.election));
            assert!(license.is_file(), "{} has no license file", entry.election);
        }
    }

    /// A change to the generator or the planning model that alters what a
    /// fixed seed draws fails here, and in the case, until the fingerprints
    /// are refreshed on purpose.
    #[test]
    fn the_fixed_seeds_draw_the_elections_their_fingerprints_record() {
        let list = SeedList::load().expect("random-seeds.json");
        let fingerprints = Fingerprints::load().expect("random-fingerprints.json");
        for product in ["ovcs", "release-10.1"] {
            let plan = Plan::load(&repository_root(), product).expect("plan");
            let drawn: Vec<(u64, String)> = list
                .seeds()
                .into_iter()
                .map(|seed| {
                    let election = generate::generate(&plan, seed, product).expect("election");
                    (seed, fingerprint(&election))
                })
                .collect();
            assert_eq!(changed_draws(&fingerprints, product, &drawn), None);
        }
    }

    #[test]
    fn a_changed_draw_names_the_seeds_and_the_refresh() {
        let fingerprints = Fingerprints {
            version: 1,
            products: BTreeMap::from([(
                "ovcs".to_string(),
                vec!["aa".to_string(), "bb".to_string()],
            )]),
        };
        let same = vec![(1, "aa".to_string()), (2, "bb".to_string())];
        assert_eq!(changed_draws(&fingerprints, "ovcs", &same), None);
        let changed = vec![(1, "aa".to_string()), (2, "cc".to_string())];
        let message = changed_draws(&fingerprints, "ovcs", &changed).expect("a change");
        assert!(message.contains("1 of 2 fixed seeds"), "{message}");
        assert!(message.contains("seeds 2)"), "{message}");
        assert!(message.contains(REFRESH), "{message}");
        assert!(changed_draws(&fingerprints, "release-10.1", &same).is_some());
    }
}
