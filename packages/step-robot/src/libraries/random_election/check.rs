// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Compares the product's count with the reference count, and checks what
//! must hold of any count whatever the reference says.

use std::collections::BTreeSet;

use serde_json::Value as Json;

use super::model::{Algorithm, CandidateKind, Election, SheetStatus};
use super::reference::{Count, Round, Tally};

/// What a lane can read of the product's count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Every result file velvet writes, and the voting screen's verdicts.
    Core,
    /// The results the stack stores: contests and leaf areas.
    Stack,
}

/// The result figures the stack stores (`save_results`,
/// `packages/windmill/src/services/ceremonies/results.rs`).
const STORED: [&str; 9] = [
    "census",
    "total_votes",
    "valid",
    "invalid_explicit",
    "invalid_implicit",
    "blank_explicit",
    "blank_implicit",
    "candidates",
    "winners",
];

/// Where `actual` differs from `expected`, one line per difference.
pub fn differences(
    election: &Election,
    expected: &Count,
    actual: &Count,
    scope: Scope,
) -> Vec<String> {
    let mut found = Vec::new();
    if scope == Scope::Core && expected.refused != actual.refused {
        found.push(format!(
            "refused ballots: expected {:?}, the voting screen refused {:?}",
            expected.refused, actual.refused
        ));
    }
    for (index, wanted) in expected.contests.iter().enumerate() {
        let Some(got) = actual.contests.get(index) else {
            found.push(format!("contest {}: no result", wanted.name));
            continue;
        };
        let at = format!("contest {}", wanted.name);
        tally(&mut found, &at, &wanted.contest, &got.contest, scope);
        for (area, wanted_area) in &wanted.areas {
            let leaf = election
                .areas
                .iter()
                .position(|found_area| found_area.name == *area)
                .is_some_and(|index| !election.parents().contains(&index));
            if scope == Scope::Stack && !leaf {
                continue;
            }
            let at = format!("contest {} area {area}", wanted.name);
            match got.areas.get(area) {
                Some(got_area) => tally(&mut found, &at, wanted_area, got_area, scope),
                None => found.push(format!("{at}: no result")),
            }
        }
        if scope == Scope::Core {
            for (area, wanted_area) in &wanted.aggregates {
                let at = format!("contest {} aggregate {area}", wanted.name);
                match got.aggregates.get(area) {
                    Some(got_area) => tally(&mut found, &at, wanted_area, got_area, scope),
                    None => found.push(format!("{at}: no result")),
                }
            }
            rounds(&mut found, &wanted.name, &wanted.rounds, &got.rounds);
        }
    }
    found
}

fn tally(found: &mut Vec<String>, at: &str, expected: &Tally, actual: &Tally, scope: Scope) {
    let (Ok(Json::Object(expected)), Ok(Json::Object(actual))) =
        (serde_json::to_value(expected), serde_json::to_value(actual))
    else {
        found.push(format!("{at}: unreadable"));
        return;
    };
    for (field, wanted) in &expected {
        if scope == Scope::Stack && !STORED.contains(&field.as_str()) {
            continue;
        }
        let got = actual.get(field).unwrap_or(&Json::Null);
        if got != wanted {
            found.push(format!("{at} {field}: expected {wanted}, got {got}"));
        }
    }
}

fn names(list: &[String]) -> BTreeSet<&str> {
    list.iter().map(String::as_str).collect()
}

fn rounds(found: &mut Vec<String>, contest: &str, expected: &[Round], actual: &[Round]) {
    if expected.len() != actual.len() {
        found.push(format!(
            "contest {contest}: expected {} rounds, got {}",
            expected.len(),
            actual.len()
        ));
    }
    for (number, (wanted, got)) in expected.iter().zip(actual).enumerate() {
        let at = format!("contest {contest} round {}", number + 1);
        if wanted.wins != got.wins {
            found.push(format!(
                "{at} wins: expected {:?}, got {:?}",
                wanted.wins, got.wins
            ));
        }
        if wanted.exhausted != got.exhausted {
            found.push(format!(
                "{at} exhausted: expected {}, got {}",
                wanted.exhausted, got.exhausted
            ));
        }
        if wanted.pending != got.pending {
            found.push(format!("{at} pending tie: expected {}", wanted.pending));
        }
        if wanted.by_lot.is_empty() {
            if wanted.winner != got.winner {
                found.push(format!(
                    "{at} winner: expected {:?}, got {:?}",
                    wanted.winner, got.winner
                ));
            }
            if names(&wanted.eliminated) != names(&got.eliminated) {
                found.push(format!(
                    "{at} eliminated: expected {:?}, got {:?}",
                    wanted.eliminated, got.eliminated
                ));
            }
        } else {
            // determine_winner_by_lot: any tied candidate wins, the rest go.
            let tied = names(&wanted.by_lot);
            let winner = got.winner.as_deref().filter(|name| tied.contains(name));
            let mut settled = names(&got.eliminated);
            if let Some(winner) = winner {
                settled.insert(winner);
            }
            if winner.is_none() || settled != tied {
                found.push(format!(
                    "{at}: a tie by lot among {:?}, got winner {:?} and eliminated {:?}",
                    wanted.by_lot, got.winner, got.eliminated
                ));
            }
        }
    }
}

/// What must hold of the product's count whatever the reference says.
/// `accepted` is how many ballots the voting screen let through.
pub fn invariants(election: &Election, actual: &Count, accepted: u64, scope: Scope) -> Vec<String> {
    let mut found = Vec::new();
    let parents = election.parents();
    for (index, (contest, result)) in election.contests.iter().zip(&actual.contests).enumerate() {
        let name = &contest.name;
        let mut tallies = vec![(format!("contest {name}"), &result.contest)];
        tallies.extend(
            result
                .areas
                .iter()
                .map(|(area, tally)| (format!("contest {name} area {area}"), tally)),
        );
        tallies.extend(
            result
                .aggregates
                .iter()
                .map(|(area, tally)| (format!("contest {name} aggregate {area}"), tally)),
        );
        for (at, tally) in &tallies {
            let invalid = tally.invalid_explicit + tally.invalid_implicit;
            if tally.total_votes != tally.valid + invalid {
                found.push(format!(
                    "{at}: valid {} and invalid {invalid} votes do not make the {} cast",
                    tally.valid, tally.total_votes
                ));
            }
            if tally.blank_explicit + tally.blank_implicit > tally.valid {
                found.push(format!("{at}: more blank votes than valid ones"));
            }
        }
        let paper: u64 = election
            .sheets
            .iter()
            .filter(|sheet| sheet.contest == index && sheet.status == SheetStatus::Approved)
            .map(super::model::Sheet::total)
            .sum();
        if result.contest.total_votes != accepted + paper {
            found.push(format!(
                "contest {name}: {} votes stored, but {accepted} ballots were cast and {paper} votes are on approved sheets",
                result.contest.total_votes
            ));
        }
        if scope == Scope::Core {
            if result.contest.ballots != accepted {
                found.push(format!(
                    "contest {name}: {} ballots counted, {accepted} cast: a refused ballot was stored or a cast one lost",
                    result.contest.ballots
                ));
            }
            let mut sum = Tally::default();
            for tally in result.areas.values() {
                add(&mut sum, tally);
            }
            let plurality = contest.algorithm == Algorithm::PluralityAtLarge;
            same_totals(
                &mut found,
                &format!("contest {name}: the areas"),
                &sum,
                &result.contest,
                plurality,
            );
            for parent in &parents {
                let Some(area) = election.areas.get(*parent) else {
                    continue;
                };
                let mut subtree = Tally::default();
                for (child, child_area) in election.areas.iter().enumerate() {
                    if election.within(child, *parent) {
                        if let Some(tally) = result.areas.get(&child_area.name) {
                            add(&mut subtree, tally);
                        }
                    }
                }
                if let Some(aggregate) = result.aggregates.get(&area.name) {
                    same_totals(
                        &mut found,
                        &format!("contest {name} aggregate {}", area.name),
                        &subtree,
                        aggregate,
                        plurality,
                    );
                }
            }
        }
        let ordinary = contest.ordinary().len() as u64;
        let seats = contest.seats.min(ordinary) as usize;
        for (at, tally) in &tallies {
            if tally.candidates.is_empty() {
                continue;
            }
            let distinct: BTreeSet<&String> = tally.winners.iter().collect();
            let blank_won = tally.winners.iter().any(|winner| {
                contest
                    .candidates
                    .iter()
                    .any(|c| c.name == *winner && c.kind == CandidateKind::ExplicitBlank)
            });
            if tally.winners.len() != seats || distinct.len() != seats || blank_won {
                found.push(format!(
                    "{at}: {:?} elected for {seats} seats",
                    tally.winners
                ));
            }
        }
    }
    found
}

fn add(sum: &mut Tally, tally: &Tally) {
    sum.ballots += tally.ballots;
    sum.total_votes += tally.total_votes;
    sum.valid += tally.valid;
    sum.invalid_explicit += tally.invalid_explicit;
    sum.invalid_implicit += tally.invalid_implicit;
    sum.blank_explicit += tally.blank_explicit;
    sum.blank_implicit += tally.blank_implicit;
    for (name, votes) in &tally.candidates {
        *sum.candidates.entry(name.clone()).or_default() += votes;
    }
}

fn same_totals(found: &mut Vec<String>, at: &str, parts: &Tally, whole: &Tally, candidates: bool) {
    let pairs = [
        ("ballots", parts.ballots, whole.ballots),
        ("total votes", parts.total_votes, whole.total_votes),
        ("valid votes", parts.valid, whole.valid),
        (
            "explicit invalid votes",
            parts.invalid_explicit,
            whole.invalid_explicit,
        ),
        (
            "implicit invalid votes",
            parts.invalid_implicit,
            whole.invalid_implicit,
        ),
        (
            "explicit blank votes",
            parts.blank_explicit,
            whole.blank_explicit,
        ),
        (
            "implicit blank votes",
            parts.blank_implicit,
            whole.blank_implicit,
        ),
    ];
    for (what, part, total) in pairs {
        if part != total {
            found.push(format!(
                "{at} add up to {part} {what}, the total says {total}"
            ));
        }
    }
    if candidates {
        for (name, votes) in &whole.candidates {
            let part = parts.candidates.get(name).copied().unwrap_or(0);
            if part != *votes {
                found.push(format!(
                    "{at} give {name} {part} votes, the total says {votes}"
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libraries::fixtures::repository_root;
    use crate::libraries::random_election::generate::{generate, Plan};
    use crate::libraries::random_election::reference::count;

    #[test]
    fn the_reference_satisfies_every_invariant() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        for seed in 1..=150 {
            let election = generate(&plan, seed, "ovcs").expect("election");
            let expected = count(&election);
            let accepted = (election.ballots.len() - expected.refused.len()) as u64;
            let broken = invariants(&election, &expected, accepted, Scope::Core);
            assert!(broken.is_empty(), "seed {seed}: {broken:?}");
            assert!(differences(&election, &expected, &expected, Scope::Core).is_empty());
        }
    }

    #[test]
    fn differences_and_broken_invariants_are_reported() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        let election = generate(&plan, 4, "ovcs").expect("election");
        let expected = count(&election);
        let mut actual = expected.clone();
        actual.contests[0].contest.valid += 1;
        let found = differences(&election, &expected, &actual, Scope::Stack);
        assert_eq!(found.len(), 1, "{found:?}");
        let accepted = (election.ballots.len() - expected.refused.len()) as u64;
        assert!(!invariants(&election, &actual, accepted, Scope::Core).is_empty());
        let mut dropped = expected.clone();
        dropped.contests[0].contest.over_votes += 1;
        assert!(differences(&election, &expected, &dropped, Scope::Stack).is_empty());
        assert_eq!(
            differences(&election, &expected, &dropped, Scope::Core).len(),
            1
        );
    }

    #[test]
    fn a_tie_by_lot_accepts_any_tied_winner() {
        let tied = vec!["Ada".to_string(), "Bo".to_string()];
        let expected = vec![Round {
            by_lot: tied.clone(),
            ..Round::default()
        }];
        let got = |winner: &str, eliminated: &str| Round {
            winner: Some(winner.to_string()),
            eliminated: vec![eliminated.to_string()],
            ..Round::default()
        };
        let mut found = Vec::new();
        rounds(&mut found, "Mayor", &expected, &[got("Bo", "Ada")]);
        rounds(&mut found, "Mayor", &expected, &[got("Ada", "Bo")]);
        assert!(found.is_empty(), "{found:?}");
        rounds(&mut found, "Mayor", &expected, &[got("Cy", "Ada")]);
        assert_eq!(found.len(), 1);
    }
}
