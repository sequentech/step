// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Draws a whole election from a seed.
//!
//! The configuration comes from the planning model
//! (`scripts/e2e/robot/planning/configuration-model.json`): for each battery in
//! [`BATTERIES`] that runs on the product line, one feasible row (its
//! exclusions and the line's own levels respected, as `plan-configurations`
//! builds them), of which the factors in [`APPLIED`] shape the election. The
//! rest (areas, contests, candidates, ballots and sheets) is drawn with
//! CPython's Mersenne Twister ([`PythonRandom`]), so a seed gives the same
//! election on every run and platform of the same checkout.
//!
//! Ballots are encrypted one contest at a time. The multi-contest codec has
//! no room for an over-vote and is the system battery's subject, so
//! `system.contest_encryption` comes with its row but is not applied.

use std::path::Path;

use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};

use super::model::{
    Algorithm, Area, Ballot, BlankPolicy, Candidate, CandidateKind, Channel, Contest, Election,
    InvalidPolicy, Mark, OverPolicy, Policies, RankPolicy, Sheet, SheetStatus, TieBreaking,
    UnderPolicy, Vote, VERSION,
};
use crate::libraries::python_random::PythonRandom;
use crate::tools::plan_configurations::{build_candidates, model_path};
use crate::tools::stories::Row;

/// The planning batteries whose rows configure a generated election.
pub const BATTERIES: [&str; 5] = ["system", "marks", "ranks", "sheets", "weights"];

/// The factors the generator applies, as `battery.factor`.
pub const APPLIED: [&str; 16] = [
    SYSTEM_ALGORITHM,
    SYSTEM_GEOGRAPHY,
    SYSTEM_WEIGHT,
    SYSTEM_SHEET,
    MARKS_INVALID,
    MARKS_OVER,
    MARKS_UNDER,
    MARKS_BLANK,
    RANKS_DUPLICATES,
    RANKS_GAPS,
    RANKS_BALLOTS,
    RANKS_TIE_BREAKING,
    SHEETS_CHANNEL,
    SHEETS_STATUS,
    SHEETS_SCOPE,
    WEIGHTS_TURNOUT,
];

const SYSTEM_ALGORITHM: &str = "system.algorithm";
const SYSTEM_GEOGRAPHY: &str = "system.geography";
pub(super) const SYSTEM_WEIGHT: &str = "system.weight";
const SYSTEM_SHEET: &str = "system.paper_sheet";
pub(super) const MARKS_INVALID: &str = "marks.invalid";
pub(super) const MARKS_OVER: &str = "marks.over";
pub(super) const MARKS_UNDER: &str = "marks.under";
pub(super) const MARKS_BLANK: &str = "marks.blank";
pub(super) const RANKS_DUPLICATES: &str = "ranks.duplicates";
pub(super) const RANKS_GAPS: &str = "ranks.gaps";
const RANKS_BALLOTS: &str = "ranks.ballots";
pub(super) const RANKS_TIE_BREAKING: &str = "ranks.tie_breaking";
const SHEETS_CHANNEL: &str = "sheets.sheet_channel";
const SHEETS_STATUS: &str = "sheets.latest_status";
const SHEETS_SCOPE: &str = "sheets.scope";
pub(super) const WEIGHTS_TURNOUT: &str = "weights.turnout";

const NESTED: &str = "parent-and-two-children";
const AREA_WEIGHTED: &str = "area-weighted";
/// The `system.weight` level without area weights.
pub(super) const UNWEIGHTED: &str = "unweighted";
const APPROVED_SHEET: &str = "approved";
const PARENT_SCOPE: &str = "parent";
const ONE_ABSTENTION: &str = "one-abstention";
/// The `weights.turnout` level where every voter votes.
pub(super) const FULL_TURNOUT: &str = "all";
const EQUAL_RANKS: &str = "attempt-equal-ranks";
const GAP_RANKS: &str = "attempt-gap";
const EXHAUSTED_RANKS: &str = "exhausted-ranking";
const PARTIAL_TIE: &str = "partial-elimination-tie";
const FULL_TIE: &str = "full-tie";

const PARENT_AREA: &str = "Region";
const AREA_NAMES: [&str; 4] = ["North", "South", "East", "West"];
const CONTEST_NAMES: [&str; 3] = ["Mayor", "Council", "Treasurer"];
const CANDIDATE_NAMES: [&str; 6] = ["Ada", "Bo", "Cy", "Di", "Ed", "Flo"];
const BLANK_NAME: &str = "Blank vote";
const WRITE_IN_NAME: &str = "Write-in";
/// What voters write on a write-in line: capitals, which both of the
/// codec's character maps hold.
const WRITTEN: [&str; 3] = ["GUS", "HAL", "IVY"];
/// Percent of plurality contests with a write-in line.
const WRITE_IN_LINE: usize = 25;

/// Fewest and most areas per election: one under `one-area`, a parent with
/// two or three children (and sometimes one more area beside it) under
/// `parent-and-two-children`.
pub const AREAS: (u64, u64) = (1, 5);
/// Percent of nested elections with one more area beside the parent, so the
/// contest also adds up areas side by side.
const BESIDE_PARENT: usize = 35;
/// Percent of contests after the first counted by the other algorithm, so
/// one election mixes plurality and instant-runoff contests.
const MIXED: usize = 25;
/// Percent of ranked contests that rank fewer candidates than they have
/// (`max_votes` one below the candidates), where a voter can over-rank.
const SHORT_RANKING: usize = 35;
/// Contests per election.
pub const CONTESTS: (u64, u64) = (1, 3);
/// Ordinary candidates per contest.
pub const CANDIDATES: (u64, u64) = (3, 6);
/// Ballots per election.
pub const BALLOTS: (u64, u64) = (20, 200);

/// The planning-model branch of a product line.
pub fn branch(product: &str) -> &'static str {
    if product == crate::libraries::product::OVCS {
        "ovcs"
    } else {
        "release/10.1"
    }
}

/// A seed's draws: CPython's `random.Random(seed)`.
pub struct Draw(PythonRandom);

impl Draw {
    /// The draws of `seed`.
    pub fn new(seed: u64) -> Self {
        let mut digits = seed.to_string();
        loop {
            // A decimal integer always seeds; the loop only satisfies the type.
            match PythonRandom::from_decimal(&digits) {
                Ok(random) => return Self(random),
                Err(_) => digits = "0".to_string(),
            }
        }
    }

    /// A whole number below `limit` (at least 1).
    pub fn below(&mut self, limit: usize) -> usize {
        self.0
            .below(u32::try_from(limit.max(1)).unwrap_or(u32::MAX))
    }

    /// A whole number from `low` to `high`, both included.
    pub fn between(&mut self, low: u64, high: u64) -> u64 {
        let span = usize::try_from(high.saturating_sub(low)).unwrap_or(usize::MAX - 1) + 1;
        low + self.below(span) as u64
    }

    /// True `percent` times in a hundred.
    pub fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    /// The items in a random order (Fisher-Yates).
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for last in (1..items.len()).rev() {
            let other = self.below(last + 1);
            items.swap(last, other);
        }
    }
}

/// `count` election seeds derived from `seed`, for the runs that add new ones.
pub fn derived_seeds(seed: u64, count: usize) -> Vec<u64> {
    let mut draw = Draw::new(seed);
    (0..count)
        .map(|_| ((draw.below(1 << 20) as u64) << 20) | draw.below(1 << 20) as u64)
        .collect()
}

/// The feasible planning rows of the batteries in [`BATTERIES`] on one branch.
pub struct Plan {
    batteries: Vec<(String, Vec<Row>)>,
}

impl Plan {
    /// The plan of `product` from the checkout's planning model.
    ///
    /// # Errors
    /// When the model cannot be read or a battery is malformed.
    pub fn load(root: &Path, product: &str) -> Result<Self, String> {
        let path = model_path(root);
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("reading {}: {error}", path.display()))?;
        let model: Json = serde_json::from_str(&text)
            .map_err(|error| format!("parsing {}: {error}", path.display()))?;
        Self::from_model(&model, product)
    }

    /// The plan of `product` from a parsed planning model.
    ///
    /// # Errors
    /// When a battery is missing or malformed.
    pub fn from_model(model: &Json, product: &str) -> Result<Self, String> {
        let branch = branch(product);
        let mut batteries = Vec::new();
        for id in BATTERIES {
            let battery = model["batteries"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|battery| battery["id"] == id)
                .ok_or_else(|| format!("the planning model has no {id} battery"))?;
            let (candidates, _, _) =
                build_candidates(battery, branch).map_err(|error| format!("{error:#}"))?;
            batteries.push((
                id.to_string(),
                candidates
                    .into_iter()
                    .map(|candidate| candidate.row)
                    .collect(),
            ));
        }
        Ok(Self { batteries })
    }

    /// The levels the feasible rows give `factor` (`battery.factor`).
    pub fn levels(&self, factor: &str) -> BTreeSet<String> {
        let Some((battery, name)) = factor.split_once('.') else {
            return BTreeSet::new();
        };
        self.batteries
            .iter()
            .filter(|(id, _)| id == battery)
            .flat_map(|(_, rows)| rows.iter())
            .filter_map(|row| row.get(name).cloned())
            .collect()
    }

    /// One feasible row per battery; the applied factors, `battery.factor` to level.
    fn draw(&self, draw: &mut Draw) -> BTreeMap<String, String> {
        let mut factors = BTreeMap::new();
        for (battery, rows) in &self.batteries {
            let Some(row) = rows.get(draw.below(rows.len())) else {
                continue;
            };
            for (factor, level) in row {
                let name = format!("{battery}.{factor}");
                if APPLIED.contains(&name.as_str()) {
                    factors.insert(name, level.clone());
                }
            }
        }
        factors
    }
}

fn level<T>(
    factors: &BTreeMap<String, String>,
    name: &str,
    parse: impl Fn(&str) -> Option<T>,
) -> Result<T, String> {
    let text = factors
        .get(name)
        .ok_or_else(|| format!("the planning model gave no level of {name}"))?;
    parse(text).ok_or_else(|| format!("{name} has the unknown level {text}"))
}

fn text<'a>(factors: &'a BTreeMap<String, String>, name: &str) -> &'a str {
    factors.get(name).map_or("", String::as_str)
}

/// Draws the election of `seed` for `product`.
///
/// # Errors
/// When the planning model gives a level the generator does not know.
pub fn generate(plan: &Plan, seed: u64, product: &str) -> Result<Election, String> {
    let mut draw = Draw::new(seed);
    let factors = plan.draw(&mut draw);
    let algorithm = level(&factors, SYSTEM_ALGORITHM, Algorithm::from_level)?;
    let policies = Policies {
        invalid: level(&factors, MARKS_INVALID, InvalidPolicy::from_level)?,
        over: level(&factors, MARKS_OVER, OverPolicy::from_level)?,
        under: level(&factors, MARKS_UNDER, UnderPolicy::from_level)?,
        blank: level(&factors, MARKS_BLANK, BlankPolicy::from_level)?,
        duplicates: level(&factors, RANKS_DUPLICATES, RankPolicy::from_level)?,
        gaps: level(&factors, RANKS_GAPS, RankPolicy::from_level)?,
        tie_breaking: level(&factors, RANKS_TIE_BREAKING, TieBreaking::from_level)?,
    };
    let areas = areas(&mut draw, &factors);
    let contests: Vec<Contest> = (0..draw.between(CONTESTS.0, CONTESTS.1))
        .map(|index| {
            let own = if index > 0 && draw.chance(MIXED) {
                match algorithm {
                    Algorithm::PluralityAtLarge => Algorithm::InstantRunoff,
                    Algorithm::InstantRunoff => Algorithm::PluralityAtLarge,
                }
            } else {
                algorithm
            };
            contest(&mut draw, index as usize, own, &policies)
        })
        .collect();
    let ballots = ballots(&mut draw, &factors, &areas, &contests);
    let sheets = if text(&factors, SYSTEM_SHEET) == APPROVED_SHEET {
        sheets(&mut draw, &factors, &areas, &contests)?
    } else {
        Vec::new()
    };
    Ok(Election {
        version: VERSION,
        seed,
        product: product.to_string(),
        factors,
        areas,
        contests,
        ballots,
        sheets,
    })
}

fn areas(draw: &mut Draw, factors: &BTreeMap<String, String>) -> Vec<Area> {
    let nested = text(factors, SYSTEM_GEOGRAPHY) == NESTED;
    let weighted = text(factors, SYSTEM_WEIGHT) == AREA_WEIGHTED;
    let area = |name: &str, parent: Option<usize>| Area {
        name: name.to_string(),
        parent,
        weight: None,
        abstentions: 0,
    };
    let mut areas = Vec::new();
    if nested {
        areas.push(area(PARENT_AREA, None));
        let children = draw.between(2, 3) as usize;
        for name in AREA_NAMES.iter().take(children) {
            areas.push(area(name, Some(0)));
        }
        if draw.chance(BESIDE_PARENT) {
            areas.push(area(AREA_NAMES[AREA_NAMES.len() - 1], None));
        }
    } else {
        // one-area: the election has one area.
        areas.push(area(AREA_NAMES[0], None));
    }
    if weighted {
        for area in &mut areas {
            area.weight = Some(draw.between(1, 5));
        }
    }
    if text(factors, WEIGHTS_TURNOUT) == ONE_ABSTENTION {
        let index = draw.below(areas.len());
        if let Some(area) = areas.get_mut(index) {
            area.abstentions = 1;
        }
    }
    areas
}

fn contest(draw: &mut Draw, index: usize, algorithm: Algorithm, policies: &Policies) -> Contest {
    let mut names = CANDIDATE_NAMES.to_vec();
    draw.shuffle(&mut names);
    let ordinary = draw.between(CANDIDATES.0, CANDIDATES.1);
    let mut candidates: Vec<Candidate> = names
        .iter()
        .take(ordinary as usize)
        .map(|name| Candidate {
            name: (*name).to_string(),
            kind: CandidateKind::Ordinary,
        })
        .collect();
    let (seats, max_votes) = match algorithm {
        Algorithm::PluralityAtLarge => {
            // Write-in lines in plurality contests only: the voting portal
            // offers them on plurality ballots.
            if draw.chance(WRITE_IN_LINE) {
                candidates.push(Candidate {
                    name: WRITE_IN_NAME.to_string(),
                    kind: CandidateKind::WriteIn,
                });
            }
            if draw.chance(30) {
                candidates.push(Candidate {
                    name: BLANK_NAME.to_string(),
                    kind: CandidateKind::ExplicitBlank,
                });
            }
            let seats = draw.between(1, (ordinary - 1).min(3));
            (seats, (seats + draw.between(0, 1)).min(ordinary))
        }
        Algorithm::InstantRunoff => {
            let short = ordinary > 2 && draw.chance(SHORT_RANKING);
            (1, if short { ordinary - 1 } else { ordinary })
        }
    };
    Contest {
        name: CONTEST_NAMES[index].to_string(),
        algorithm,
        seats,
        min_votes: draw.between(0, 1),
        max_votes,
        candidates,
        policies: policies.clone(),
    }
}

/// How the valid rankings of a ranked contest spread their first choices.
struct Rankings {
    /// First choices in turn, when the planning row asks for a tie.
    firsts: Vec<usize>,
    /// Valid rankings drawn so far.
    drawn: usize,
}

fn ballots(
    draw: &mut Draw,
    factors: &BTreeMap<String, String>,
    areas: &[Area],
    contests: &[Contest],
) -> Vec<Ballot> {
    let shares: Vec<usize> = areas.iter().map(|_| draw.below(5) + 1).collect();
    let mut rankings: Vec<Rankings> = contests
        .iter()
        .map(|contest| {
            let ordinary = contest.ordinary();
            let firsts = match text(factors, RANKS_BALLOTS) {
                FULL_TIE => ordinary,
                // Every candidate twice but the last two, who tie for the fewest.
                PARTIAL_TIE if ordinary.len() > 2 => {
                    let (most, last) = ordinary.split_at(ordinary.len() - 2);
                    most.iter().chain(most).chain(last).copied().collect()
                }
                _ => Vec::new(),
            };
            Rankings { firsts, drawn: 0 }
        })
        .collect();
    let count = draw.between(BALLOTS.0, BALLOTS.1);
    (0..count)
        .map(|_| {
            let mut pick = draw.below(shares.iter().sum());
            let mut area = 0;
            for (index, share) in shares.iter().enumerate() {
                if pick < *share {
                    area = index;
                    break;
                }
                pick -= share;
            }
            let votes = contests
                .iter()
                .zip(rankings.iter_mut())
                .map(|(contest, ranking)| match contest.algorithm {
                    Algorithm::PluralityAtLarge => {
                        let vote = plurality_vote(draw, contest);
                        written(draw, contest, vote)
                    }
                    Algorithm::InstantRunoff => ranked_vote(draw, factors, contest, ranking),
                })
                .collect();
            Ballot { area, votes }
        })
        .collect()
}

fn marks(candidates: &[usize]) -> Vec<Mark> {
    candidates
        .iter()
        .map(|candidate| Mark {
            candidate: *candidate,
            position: 0,
        })
        .collect()
}

fn some_of(draw: &mut Draw, candidates: &[usize], count: u64) -> Vec<usize> {
    let mut chosen = candidates.to_vec();
    draw.shuffle(&mut chosen);
    chosen.truncate(count as usize);
    chosen
}

/// The names a voter writes on the write-in lines they marked.
fn written(draw: &mut Draw, contest: &Contest, mut vote: Vote) -> Vote {
    for mark in &vote.marks {
        let line = contest
            .candidates
            .get(mark.candidate)
            .is_some_and(|candidate| candidate.kind == CandidateKind::WriteIn);
        if line {
            let name = WRITTEN[draw.below(WRITTEN.len())];
            vote.write_ins.insert(mark.candidate, name.to_string());
        }
    }
    vote
}

/// A plurality voter: mostly valid marks, up to the maximum, and sometimes a
/// blank, explicit blank, explicit invalid, mixed or over-voted contest.
fn plurality_vote(draw: &mut Draw, contest: &Contest) -> Vote {
    let ordinary = contest.ordinary();
    let blank = contest.explicit_blank();
    let max = contest.max_votes;
    let gesture = draw.below(100);
    let valid = |draw: &mut Draw| {
        let count = draw.between(1, max);
        marks(&some_of(draw, &ordinary, count))
    };
    match (gesture, blank) {
        (0..=7, _) => Vote::default(),
        (8..=13, _) => {
            // The portal clears the other marks under the exclusive policy.
            let exclusive = contest.policies.invalid == InvalidPolicy::AllowedWithExclusiveExplicit;
            Vote {
                explicit_invalid: true,
                marks: if exclusive || draw.chance(50) {
                    Vec::new()
                } else {
                    valid(draw)
                },
                ..Vote::default()
            }
        }
        (14..=19, Some(blank)) => Vote {
            explicit_invalid: false,
            marks: marks(&[blank]),
            ..Vote::default()
        },
        // The disabling policy keeps a voter from marking past the maximum.
        (20..=25, _)
            if contest.policies.over != OverPolicy::NotAllowedWithMsgAndDisable
                && max < ordinary.len() as u64 =>
        {
            let count = draw.between(max + 1, ordinary.len() as u64);
            Vote {
                explicit_invalid: false,
                marks: marks(&some_of(draw, &ordinary, count)),
                ..Vote::default()
            }
        }
        (26..=29, Some(blank)) if max > 1 => {
            let mut chosen = some_of(draw, &ordinary, 1);
            chosen.push(blank);
            Vote {
                explicit_invalid: false,
                marks: marks(&chosen),
                ..Vote::default()
            }
        }
        _ => Vote {
            explicit_invalid: false,
            marks: valid(draw),
            ..Vote::default()
        },
    }
}

fn ranking(candidates: &[usize]) -> Vec<Mark> {
    candidates
        .iter()
        .enumerate()
        .map(|(position, candidate)| Mark {
            candidate: *candidate,
            position: position as u64,
        })
        .collect()
}

/// A ranked voter: mostly valid rankings, sometimes blank, explicitly invalid,
/// with two equal ranks or a skipped rank, as often as the planning row asks.
fn ranked_vote(
    draw: &mut Draw,
    factors: &BTreeMap<String, String>,
    contest: &Contest,
    rankings: &mut Rankings,
) -> Vote {
    let ordinary = contest.ordinary();
    // A voter ranks at most max_votes candidates, except when over-ranking.
    let total = (ordinary.len() as u64).min(contest.max_votes);
    let gestures = text(factors, RANKS_BALLOTS);
    let equal = if gestures == EQUAL_RANKS { 15 } else { 3 };
    let gap = if gestures == GAP_RANKS { 15 } else { 3 };
    let gesture = draw.below(100);
    if gesture < 7 {
        return Vote::default();
    }
    if gesture < 12 {
        let exclusive = contest.policies.invalid == InvalidPolicy::AllowedWithExclusiveExplicit;
        let count = draw.between(1, total);
        return Vote {
            explicit_invalid: true,
            marks: if exclusive {
                Vec::new()
            } else {
                ranking(&some_of(draw, &ordinary, count))
            },
            ..Vote::default()
        };
    }
    if gesture < 12 + equal {
        let count = draw.between(2, total);
        let mut marks = ranking(&some_of(draw, &ordinary, count));
        let twin = draw.between(1, count - 1) as usize;
        let before = marks.get(twin - 1).map_or(0, |mark| mark.position);
        if let Some(mark) = marks.get_mut(twin) {
            mark.position = before;
        }
        return Vote {
            explicit_invalid: false,
            marks,
            ..Vote::default()
        };
    }
    // Over-ranking: one candidate more than max_votes, and since no rank can
    // reach max_votes (the codec's digit), two share the last rank.
    if gesture < 12 + equal + 4 && contest.max_votes < ordinary.len() as u64 {
        let count = contest.max_votes + 1;
        let mut marks = ranking(&some_of(draw, &ordinary, count));
        if let Some(last) = marks.last_mut() {
            last.position = contest.max_votes - 1;
        }
        return Vote {
            explicit_invalid: false,
            marks,
            ..Vote::default()
        };
    }
    if gesture < 12 + equal + gap {
        let count = draw.between(1, total - 1);
        let mut marks = ranking(&some_of(draw, &ordinary, count));
        let cut = draw.below(count as usize);
        for mark in marks.iter_mut().skip(cut) {
            mark.position += 1;
        }
        return Vote {
            explicit_invalid: false,
            marks,
            ..Vote::default()
        };
    }
    let longest = if gestures == EXHAUSTED_RANKS && draw.chance(50) {
        2.min(total)
    } else {
        total
    };
    let count = draw.between(1, longest);
    let mut chosen = some_of(draw, &ordinary, count);
    if let Some(first) = rankings
        .firsts
        .get(rankings.drawn % rankings.firsts.len().max(1))
        .copied()
    {
        rankings.drawn += 1;
        chosen.retain(|candidate| *candidate != first);
        chosen.insert(0, first);
        chosen.truncate(count as usize);
    }
    Vote {
        explicit_invalid: false,
        marks: ranking(&chosen),
        ..Vote::default()
    }
}

fn sheets(
    draw: &mut Draw,
    factors: &BTreeMap<String, String>,
    areas: &[Area],
    contests: &[Contest],
) -> Result<Vec<Sheet>, String> {
    let channel = level(factors, SHEETS_CHANNEL, Channel::from_level)?;
    let latest = level(factors, SHEETS_STATUS, SheetStatus::from_level)?;
    let nested = areas.iter().any(|area| area.parent.is_some());
    let mut sheets = Vec::new();
    for (index, contest) in contests.iter().enumerate() {
        // Counting an approved sheet in a ranked contest is unsettled; the
        // planning model excludes it (system: instant-runoff with paper_sheet approved).
        if contest.algorithm != Algorithm::PluralityAtLarge {
            continue;
        }
        let first = match (nested, text(factors, SHEETS_SCOPE) == PARENT_SCOPE) {
            (true, true) => 0,
            (true, false) => 1 + draw.below(areas.len() - 1),
            (false, _) => draw.below(areas.len()),
        };
        let second = (first + 1 + draw.below(areas.len() - 1)) % areas.len();
        for (area, status) in [(first, SheetStatus::Approved), (second, latest)] {
            let votes = contest
                .candidates
                .iter()
                .map(|candidate| match candidate.kind {
                    CandidateKind::Ordinary | CandidateKind::WriteIn => draw.between(0, 12),
                    CandidateKind::ExplicitBlank => 0,
                })
                .collect();
            sheets.push(Sheet {
                contest: index,
                area,
                channel,
                status,
                votes,
                blank: draw.between(0, 3),
                invalid_explicit: draw.between(0, 2),
                invalid_implicit: draw.between(0, 2),
            });
        }
    }
    Ok(sheets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libraries::fixtures::repository_root;

    fn plan(product: &str) -> Plan {
        Plan::load(&repository_root(), product).expect("the planning model")
    }

    #[test]
    fn a_seed_always_draws_the_same_election() {
        let plan = plan("ovcs");
        for seed in [1, 2, 77, 123_456_789] {
            let first = generate(&plan, seed, "ovcs").expect("election");
            let again = generate(&plan, seed, "ovcs").expect("election");
            assert_eq!(first, again);
            assert!(
                first.problems().is_empty(),
                "{seed}: {:?}",
                first.problems()
            );
        }
        assert_ne!(
            generate(&plan, 1, "ovcs").expect("election"),
            generate(&plan, 2, "ovcs").expect("election")
        );
    }

    #[test]
    fn every_election_fits_the_bounds_and_the_planning_exclusions() {
        for product in ["ovcs", "release-10.1"] {
            let plan = plan(product);
            for seed in 1..=300 {
                let election = generate(&plan, seed, product).expect("election");
                assert!(
                    election.problems().is_empty(),
                    "{seed}: {:?}",
                    election.problems()
                );
                let areas = election.areas.len() as u64;
                assert!((AREAS.0..=AREAS.1).contains(&areas));
                let ballots = election.ballots.len() as u64;
                assert!((BALLOTS.0..=BALLOTS.1).contains(&ballots));
                for contest in &election.contests {
                    let people = contest
                        .candidates
                        .iter()
                        .filter(|candidate| candidate.kind == CandidateKind::Ordinary)
                        .count() as u64;
                    assert!((CANDIDATES.0..=CANDIDATES.1).contains(&people));
                }
                // system excludes instant-runoff with approved sheets: a
                // ranked contest has none of its own.
                for sheet in &election.sheets {
                    assert_eq!(
                        election.contests[sheet.contest].algorithm,
                        Algorithm::PluralityAtLarge
                    );
                }
                for name in election.factors.keys() {
                    assert!(APPLIED.contains(&name.as_str()), "{name}");
                }
            }
        }
    }

    #[test]
    fn seeds_reach_every_applied_level_and_every_kind_of_vote() {
        let plan = plan("ovcs");
        let mut seen: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut kinds = (false, false, false, false);
        for seed in 1..=200 {
            let election = generate(&plan, seed, "ovcs").expect("election");
            for (name, level) in &election.factors {
                let levels = seen.entry(name.clone()).or_default();
                if !levels.contains(level) {
                    levels.push(level.clone());
                }
            }
            for ballot in &election.ballots {
                for (vote, contest) in ballot.votes.iter().zip(&election.contests) {
                    let marked = vote.marks.len() as u64;
                    kinds.0 |= marked == 0 && !vote.explicit_invalid;
                    kinds.1 |= vote.explicit_invalid;
                    kinds.2 |= marked > contest.max_votes;
                    kinds.3 |= marked > 0 && marked < contest.max_votes;
                }
            }
        }
        assert_eq!(seen[SYSTEM_ALGORITHM].len(), 2);
        assert_eq!(seen[MARKS_INVALID].len(), InvalidPolicy::ALL.len());
        assert_eq!(seen[MARKS_OVER].len(), OverPolicy::ALL.len());
        assert_eq!(seen[SHEETS_STATUS].len(), SheetStatus::ALL.len());
        assert_eq!(
            kinds,
            (true, true, true, true),
            "blank, invalid, over and under votes"
        );
    }

    /// What the fixed seeds reach, per product line, with how many seeds
    /// reach it: the pinned elections of random-seeds.json cover the rest.
    pub fn reach(product: &str) -> BTreeMap<&'static str, usize> {
        use crate::libraries::random_election::reference::count;
        let plan = plan(product);
        let mut found: BTreeMap<&'static str, usize> = BTreeMap::new();
        for seed in 1..=200 {
            let election = generate(&plan, seed, product).expect("election");
            let mut hit = |what: &'static str, yes: bool| {
                if yes {
                    *found.entry(what).or_default() += 1;
                }
            };
            hit("one area", election.areas.len() == 1);
            hit("nested areas", !election.parents().is_empty());
            hit(
                "an area beside a parent",
                !election.parents().is_empty()
                    && election
                        .areas
                        .iter()
                        .filter(|area| area.parent.is_none())
                        .count()
                        > 1,
            );
            let algorithms: Vec<Algorithm> =
                election.contests.iter().map(|c| c.algorithm).collect();
            hit(
                "mixed algorithms",
                algorithms.contains(&Algorithm::PluralityAtLarge)
                    && algorithms.contains(&Algorithm::InstantRunoff),
            );
            hit(
                "a marked write-in",
                election
                    .ballots
                    .iter()
                    .any(|ballot| ballot.votes.iter().any(|vote| !vote.write_ins.is_empty())),
            );
            hit(
                "a ranked over-vote",
                election.ballots.iter().any(|ballot| {
                    ballot
                        .votes
                        .iter()
                        .zip(&election.contests)
                        .any(|(vote, contest)| {
                            contest.algorithm == Algorithm::InstantRunoff
                                && vote.marks.len() as u64 > contest.max_votes
                        })
                }),
            );
            let counted = count(&election);
            let last_rounds = || {
                counted
                    .contests
                    .iter()
                    .filter_map(|contest| contest.rounds.last())
            };
            hit("a tie by lot", last_rounds().any(|round| round.open_lot()));
            hit("a pending tie", last_rounds().any(|round| round.pending));
            hit(
                "weighted areas",
                election.areas.iter().any(|area| area.weight.is_some()),
            );
            hit("paper sheets", !election.sheets.is_empty());
        }
        found
    }

    #[test]
    fn the_fixed_seeds_reach_every_shape_of_election() {
        for product in ["ovcs", "release-10.1"] {
            let found = reach(product);
            println!("{product}: {found:?}");
            for what in [
                "one area",
                "nested areas",
                "an area beside a parent",
                "mixed algorithms",
                "a marked write-in",
                "a ranked over-vote",
                "weighted areas",
                "paper sheets",
            ] {
                assert!(
                    found.get(what).copied().unwrap_or(0) >= 3,
                    "{product}: {what}: {found:?}"
                );
            }
        }
    }

    #[test]
    fn derived_seeds_are_fixed_by_their_seed() {
        assert_eq!(derived_seeds(9, 3), derived_seeds(9, 3));
        assert_ne!(derived_seeds(9, 3), derived_seeds(10, 3));
        assert!(derived_seeds(9, 0).is_empty());
    }
}
