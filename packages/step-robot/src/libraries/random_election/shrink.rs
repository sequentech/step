// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Shrinks a failing election to a smaller one that still fails, so the
//! failure record shows as little as it can.
//!
//! The passes run in order until none makes progress: ballots (halves, then
//! one at a time), candidates, contests, areas, and last every applied factor
//! back to its default level. A candidate election is only tried when it is
//! well formed ([`Election::problems`]).

use serde::{Deserialize, Serialize};

use super::generate;
use super::model::{Algorithm, Election, Policies};

/// The size of an election, before and after shrinking.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    /// Ballots.
    pub ballots: usize,
    /// Contests.
    pub contests: usize,
    /// Candidates over every contest.
    pub candidates: usize,
    /// Areas.
    pub areas: usize,
    /// Paper tally sheets.
    pub sheets: usize,
}

impl Size {
    /// The size of `election`.
    pub fn of(election: &Election) -> Self {
        Self {
            ballots: election.ballots.len(),
            contests: election.contests.len(),
            candidates: election
                .contests
                .iter()
                .map(|contest| contest.candidates.len())
                .sum(),
            areas: election.areas.len(),
            sheets: election.sheets.len(),
        }
    }
}

/// The smallest failing election found.
#[derive(Clone, Debug)]
pub struct Shrunk {
    /// The election.
    pub election: Election,
    /// How many candidate elections were tried.
    pub attempts: usize,
}

/// The factor levels a shrunk election falls back to, `battery.factor` to
/// level: the model's default policies and the generator's plain levels.
fn default_levels() -> [(&'static str, &'static str); 9] {
    let defaults = Policies::default();
    [
        (generate::MARKS_INVALID, defaults.invalid.as_str()),
        (generate::MARKS_OVER, defaults.over.as_str()),
        (generate::MARKS_UNDER, defaults.under.as_str()),
        (generate::MARKS_BLANK, defaults.blank.as_str()),
        (generate::RANKS_DUPLICATES, defaults.duplicates.as_str()),
        (generate::RANKS_GAPS, defaults.gaps.as_str()),
        (generate::RANKS_TIE_BREAKING, defaults.tie_breaking.as_str()),
        (generate::SYSTEM_WEIGHT, generate::UNWEIGHTED),
        (generate::WEIGHTS_TURNOUT, generate::FULL_TURNOUT),
    ]
}

/// Shrinks `election` while `fails` holds, trying at most `budget` elections.
///
/// # Errors
/// The first error `fails` returns: a run that cannot decide is not a pass.
pub fn shrink(
    election: &Election,
    budget: usize,
    fails: impl FnMut(&Election) -> Result<bool, String>,
) -> Result<Shrunk, String> {
    let mut search = Search {
        best: election.clone(),
        attempts: 0,
        budget,
        fails,
    };
    loop {
        let mut progress = false;
        // Ballots: keep either half while that still fails.
        while search.best.ballots.len() > 1 {
            let half = search.best.ballots.len() / 2;
            let mut first = search.best.clone();
            first.ballots.truncate(half);
            if search.try_one(first)? {
                progress = true;
                continue;
            }
            let mut second = search.best.clone();
            second.ballots.drain(..half);
            if search.try_one(second)? {
                progress = true;
                continue;
            }
            break;
        }
        // Ballots one at a time, from the last.
        let mut index = search.best.ballots.len();
        while index > 0 {
            index -= 1;
            let mut fewer = search.best.clone();
            if index < fewer.ballots.len() {
                fewer.ballots.remove(index);
                progress |= search.try_one(fewer)?;
            }
        }
        for contest in (0..search.best.contests.len()).rev() {
            let count = search
                .best
                .contests
                .get(contest)
                .map_or(0, |found| found.candidates.len());
            for candidate in (0..count).rev() {
                let smaller = without_candidate(&search.best, contest, candidate);
                progress |= search.try_one(smaller)?;
            }
        }
        for contest in (0..search.best.contests.len()).rev() {
            let smaller = without_contest(&search.best, contest);
            progress |= search.try_one(smaller)?;
        }
        for area in (0..search.best.areas.len()).rev() {
            let smaller = without_area(&search.best, area);
            progress |= search.try_one(smaller)?;
        }
        for (factor, _) in default_levels() {
            let plain = with_default(&search.best, factor);
            progress |= search.try_one(plain)?;
        }
        if !progress || search.attempts >= search.budget {
            return Ok(Shrunk {
                election: search.best,
                attempts: search.attempts,
            });
        }
    }
}

/// The search state: the smallest failing election so far.
struct Search<F> {
    /// The smallest failing election.
    best: Election,
    /// Elections tried.
    attempts: usize,
    /// Elections that may be tried.
    budget: usize,
    /// Whether an election still fails.
    fails: F,
}

impl<F: FnMut(&Election) -> Result<bool, String>> Search<F> {
    /// Tries `candidate`, keeping it when it is well formed, new and still fails.
    fn try_one(&mut self, candidate: Election) -> Result<bool, String> {
        if self.attempts >= self.budget
            || !candidate.problems().is_empty()
            || candidate == self.best
        {
            return Ok(false);
        }
        self.attempts += 1;
        if (self.fails)(&candidate)? {
            self.best = candidate;
            return Ok(true);
        }
        Ok(false)
    }
}

/// `election` without one candidate of one contest; ranked contests keep one
/// rank per candidate, plurality contests their limits where they still fit.
pub fn without_candidate(election: &Election, contest: usize, candidate: usize) -> Election {
    let mut smaller = election.clone();
    let Some(target) = smaller.contests.get_mut(contest) else {
        return smaller;
    };
    if candidate >= target.candidates.len() {
        return smaller;
    }
    target.candidates.remove(candidate);
    let ordinary = target.ordinary().len() as u64;
    match target.algorithm {
        Algorithm::InstantRunoff => target.max_votes = ordinary,
        Algorithm::PluralityAtLarge => target.max_votes = target.max_votes.min(ordinary),
    }
    for ballot in &mut smaller.ballots {
        if let Some(vote) = ballot.votes.get_mut(contest) {
            vote.marks.retain(|mark| mark.candidate != candidate);
            for mark in &mut vote.marks {
                if mark.candidate > candidate {
                    mark.candidate -= 1;
                }
            }
        }
    }
    for sheet in &mut smaller.sheets {
        if sheet.contest == contest && candidate < sheet.votes.len() {
            sheet.votes.remove(candidate);
        }
    }
    smaller
}

/// `election` without one contest.
pub fn without_contest(election: &Election, contest: usize) -> Election {
    let mut smaller = election.clone();
    if contest >= smaller.contests.len() {
        return smaller;
    }
    smaller.contests.remove(contest);
    for ballot in &mut smaller.ballots {
        if contest < ballot.votes.len() {
            ballot.votes.remove(contest);
        }
    }
    smaller.sheets.retain(|sheet| sheet.contest != contest);
    for sheet in &mut smaller.sheets {
        if sheet.contest > contest {
            sheet.contest -= 1;
        }
    }
    smaller
}

/// `election` without one area, its ballots and sheets; its children lose
/// their parent.
pub fn without_area(election: &Election, area: usize) -> Election {
    let mut smaller = election.clone();
    if area >= smaller.areas.len() {
        return smaller;
    }
    smaller.areas.remove(area);
    let shift = |index: usize| if index > area { index - 1 } else { index };
    for other in &mut smaller.areas {
        other.parent = match other.parent {
            Some(parent) if parent == area => None,
            parent => parent.map(shift),
        };
    }
    smaller.ballots.retain(|ballot| ballot.area != area);
    for ballot in &mut smaller.ballots {
        ballot.area = shift(ballot.area);
    }
    smaller.sheets.retain(|sheet| sheet.area != area);
    for sheet in &mut smaller.sheets {
        sheet.area = shift(sheet.area);
    }
    smaller
}

/// `election` with one applied factor back at its default level.
pub fn with_default(election: &Election, factor: &str) -> Election {
    let mut plain = election.clone();
    let defaults = Policies::default();
    for contest in &mut plain.contests {
        let policies = &mut contest.policies;
        match factor {
            generate::MARKS_INVALID => policies.invalid = defaults.invalid,
            generate::MARKS_OVER => policies.over = defaults.over,
            generate::MARKS_UNDER => policies.under = defaults.under,
            generate::MARKS_BLANK => policies.blank = defaults.blank,
            generate::RANKS_DUPLICATES => policies.duplicates = defaults.duplicates,
            generate::RANKS_GAPS => policies.gaps = defaults.gaps,
            generate::RANKS_TIE_BREAKING => policies.tie_breaking = defaults.tie_breaking,
            _ => {}
        }
    }
    for area in &mut plain.areas {
        match factor {
            generate::SYSTEM_WEIGHT => area.weight = None,
            generate::WEIGHTS_TURNOUT => area.abstentions = 0,
            _ => {}
        }
    }
    if let Some((_, level)) = default_levels().iter().find(|(name, _)| *name == factor) {
        if plain.factors.contains_key(factor) {
            plain
                .factors
                .insert(factor.to_string(), (*level).to_string());
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libraries::fixtures::repository_root;
    use crate::libraries::random_election::generate::{generate, Plan};
    use crate::libraries::random_election::model::InvalidPolicy;

    fn election(seed: u64) -> Election {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        generate(&plan, seed, "ovcs").expect("election")
    }

    #[test]
    fn shrinks_to_the_one_ballot_that_fails() {
        let original = election(5);
        let culprit = original.ballots[original.ballots.len() / 3].clone();
        let shrunk = shrink(&original, 10_000, |candidate| {
            Ok(candidate.ballots.contains(&culprit))
        })
        .expect("shrink");
        assert_eq!(shrunk.election.ballots.len(), 1);
        assert!(shrunk.election.problems().is_empty());
        assert!(shrunk.attempts > 0);
    }

    #[test]
    fn shrinks_contests_candidates_and_areas_too() {
        let original = (1..)
            .map(election)
            .find(|e| e.contests.len() > 1 && e.areas.len() > 2)
            .expect("a big election");
        let shrunk = shrink(&original, 10_000, |candidate| {
            Ok(candidate.ballots.len() >= 3)
        })
        .expect("shrink");
        let size = Size::of(&shrunk.election);
        assert_eq!(size.ballots, 3);
        assert_eq!(size.contests, 1);
        assert!(size.candidates <= 3, "{size:?}");
        assert!(size.areas <= 3);
        for (factor, level) in default_levels() {
            if let Some(found) = shrunk.election.factors.get(factor) {
                assert_eq!(found, level, "{factor}");
            }
        }
    }

    /// Review F14: the shrinker named the factors and their default levels
    /// in literals the generator and the planning model could leave behind.
    #[test]
    fn the_default_levels_are_levels_of_the_planning_model() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        for (factor, level) in default_levels() {
            assert!(
                generate::APPLIED.contains(&factor),
                "{factor} is not a factor the generator applies"
            );
            let levels = plan.levels(factor);
            assert!(
                levels.contains(level),
                "{factor}: {level} is not one of {levels:?}"
            );
        }
    }

    #[test]
    fn keeps_the_factor_a_failure_needs() {
        let mut original = election(9);
        for contest in &mut original.contests {
            contest.policies.invalid = InvalidPolicy::NotAllowed;
        }
        let shrunk = shrink(&original, 10_000, |candidate| {
            Ok(candidate.contests[0].policies.invalid == InvalidPolicy::NotAllowed)
        })
        .expect("shrink");
        assert_eq!(
            shrunk.election.contests[0].policies.invalid,
            InvalidPolicy::NotAllowed
        );
        assert!(shrunk.election.ballots.len() <= 1);
    }

    #[test]
    fn a_passing_election_is_returned_unchanged_and_errors_stop_the_search() {
        let original = election(3);
        let same = shrink(&original, 10_000, |_| Ok(false)).expect("shrink");
        assert_eq!(same.election, original);
        let budget = shrink(&original, 0, |_| Ok(true)).expect("shrink");
        assert_eq!(budget.attempts, 0);
        assert!(shrink(&original, 10, |_| Err("velvet failed".to_string())).is_err());
    }

    #[test]
    fn removing_parts_keeps_indices_consistent() {
        let original = (1..)
            .map(election)
            .find(|e| e.areas.iter().any(|area| area.parent.is_some()) && !e.sheets.is_empty())
            .expect("a nested election with sheets");
        let without_parent = without_area(&original, 0);
        assert!(without_parent
            .areas
            .iter()
            .all(|area| area.parent.is_none()));
        assert!(
            without_parent.problems().is_empty(),
            "{:?}",
            without_parent.problems()
        );
        let first = without_candidate(&original, 0, 0);
        assert!(first.problems().is_empty() || original.contests[0].ordinary().len() <= 3);
    }
}
