// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Compares the product's count with the reference count, and checks what
//! must hold of any count whatever the reference says.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value as Json;

use super::lot::Draw;
use super::model::{Algorithm, CandidateKind, Contest, Election, SheetStatus};
use super::reference::{micro_percent, ContestCount, Count, Round, SeatTie, Tally};

/// What a lane can read of the product's count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Every result file velvet writes, and the voting screen's verdicts.
    Core,
    /// The results the stack stores: contests and every area's own ballots
    /// (windmill's `save_results` stores velvet's reports that are not
    /// aggregates, `read_reports` in velvet's `generate_reports.rs`).
    Stack,
}

/// The result figures the stack stores (`save_results`,
/// `packages/windmill/src/services/ceremonies/results.rs`).
const STORED: [&str; 10] = [
    "census",
    "total_votes",
    "valid",
    "invalid_explicit",
    "invalid_implicit",
    "blank_explicit",
    "blank_implicit",
    "candidates",
    "winners",
    "tie",
];

/// Where `actual` differs from `expected`, one line per difference.
pub fn differences(expected: &Count, actual: &Count, scope: Scope) -> Vec<String> {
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
        tally(&mut found, &at, &settled(wanted, got), &got.contest, scope);
        seat_draws(&mut found, &at, &wanted.contest, &got.contest);
        // The stack stores one result per area, a parent's own ballots
        // included; velvet's children aggregates are not stored.
        for (area, wanted_area) in &wanted.areas {
            let at = format!("contest {} area {area}", wanted.name);
            match got.areas.get(area) {
                Some(got_area) => {
                    tally(
                        &mut found,
                        &at,
                        &settle_seats(wanted_area, got_area),
                        got_area,
                        scope,
                    );
                    seat_draws(&mut found, &at, wanted_area, got_area);
                }
                None => found.push(format!("{at}: no result")),
            }
        }
        if scope == Scope::Core {
            for (area, wanted_area) in &wanted.aggregates {
                let at = format!("contest {} aggregate {area}", wanted.name);
                match got.aggregates.get(area) {
                    Some(got_area) => {
                        tally(
                            &mut found,
                            &at,
                            &settle_seats(wanted_area, got_area),
                            got_area,
                            scope,
                        );
                        seat_draws(&mut found, &at, wanted_area, got_area);
                    }
                    None => found.push(format!("{at}: no result")),
                }
            }
        }
        // The stack reads the rounds from the stored result's annotations.
        rounds(&mut found, &wanted.name, &wanted.rounds, &got.rounds);
    }
    found
}

/// The reference contest result with a full tie by lot settled as the
/// product's recorded lot settled it: the contest elects the drawn candidate,
/// whatever the order of names among the tied counts. Without a recorded draw
/// among the tied candidates the seat stays empty, and [`rounds`] says why.
/// A tie for the last seats of a count is settled by [`settle_seats`].
pub fn settled(expected: &ContestCount, actual: &ContestCount) -> Tally {
    let mut total = settle_seats(&expected.contest, &actual.contest);
    let lot = expected
        .rounds
        .last()
        .filter(|round| round.open_lot())
        .map(|round| (expected.rounds.len() - 1, &round.by_lot));
    if let Some((index, tied)) = lot {
        total.winners = actual
            .rounds
            .get(index)
            .and_then(|round| round.drawn.clone())
            .filter(|drawn| tied.contains(drawn))
            .into_iter()
            .collect();
    }
    total
}

/// The reference tally with its tie for the last seats settled as the
/// product's lot settled it: the tied candidates it drew, one per seat, join
/// the candidates elected above the tie, in winning order (more votes, then
/// the name). A draw that is not one distinct tied candidate per seat
/// settles nothing, and the comparison shows it. A tie the contest leaves to
/// an external procedure stays as it is: its seats are empty.
pub fn settle_seats(expected: &Tally, actual: &Tally) -> Tally {
    let mut settled = expected.clone();
    let (Some(tie), Some(got)) = (settled.tie.as_mut(), actual.tie.as_ref()) else {
        return settled;
    };
    if tie.pending || got.tied != tie.tied {
        return settled;
    }
    let drawn = names(&got.drawn);
    let valid = got.drawn.len() as u64 == tie.seats
        && drawn.len() == got.drawn.len()
        && got.drawn.iter().all(|name| tie.tied.contains(name));
    if !valid {
        return settled;
    }
    tie.drawn = got.drawn.clone();
    settled.winners.extend(got.drawn.iter().cloned());
    let votes = |name: &String| settled.candidates.get(name).copied().unwrap_or(0);
    let mut ranked: Vec<(u64, String)> = settled
        .winners
        .iter()
        .map(|name| (votes(name), name.clone()))
        .collect();
    ranked.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
    settled.winners = ranked.into_iter().map(|(_, name)| name).collect();
    settled
}

/// The draws a lot that settles the reference's tie for the last seats
/// `tie` makes, drawing `drawn` in this order: one per seat, each among the
/// tied candidates the earlier draws left, with the tie's votes and seats
/// and no round (`TieBreak`, `packages/velvet/src/pipes/do_tally/tie_break.rs`).
pub fn seat_tie_draws(tie: &SeatTie, drawn: &[String]) -> Vec<Draw> {
    let mut left = tie.tied.clone();
    left.sort();
    drawn
        .iter()
        .enumerate()
        .map(|(seat, chosen)| {
            let draw = Draw {
                round: None,
                votes: tie.votes,
                seats: tie.seats,
                seat: seat as u64,
                tied: left.clone(),
                chosen: chosen.clone(),
                carried: None,
            };
            left.retain(|name| name != chosen);
            draw
        })
        .collect()
}

/// The draw that settles the reference's full tie of round `number` (from
/// 1), `round`, drawing `drawn`: one seat among the tied candidates, with
/// the votes each has in the round (`determine_winner_by_lot`).
pub fn round_draw(number: usize, round: &Round, drawn: &str) -> Draw {
    let mut tied = round.by_lot.clone();
    tied.sort();
    Draw {
        round: Some(number as u64),
        votes: tied
            .first()
            .and_then(|name| round.wins.get(name))
            .copied()
            .unwrap_or(0),
        seats: 1,
        seat: 0,
        tied,
        chosen: drawn.to_string(),
        carried: None,
    }
}

/// Each recorded draw against the reference's tie: a draw where the
/// reference has no tie, or one the contest leaves to an external
/// procedure, is wrong, and so is one for another tie (its candidates,
/// votes, seats or round) or out of the order of the seats. Where the draw
/// came from (`carried`) is [`super::lot`]'s check.
fn draws_match(found: &mut Vec<String>, at: &str, expected: &[Draw], actual: &[Draw]) {
    let strip = |draws: &[Draw]| -> Vec<Draw> {
        draws
            .iter()
            .map(|draw| Draw {
                carried: None,
                ..draw.clone()
            })
            .collect()
    };
    if strip(expected) != strip(actual) {
        found.push(format!(
            "{at}: the lot recorded {actual:?}, the reference's tie draws {expected:?}"
        ));
    }
}

fn seat_draws(found: &mut Vec<String>, at: &str, expected: &Tally, actual: &Tally) {
    let recorded = actual
        .tie
        .as_ref()
        .map(|tie| tie.draws.as_slice())
        .unwrap_or_default();
    let wanted = match &expected.tie {
        Some(tie) if !tie.pending => {
            let drawn = actual
                .tie
                .as_ref()
                .map(|got| got.drawn.clone())
                .unwrap_or_default();
            seat_tie_draws(tie, &drawn)
        }
        _ => Vec::new(),
    };
    draws_match(found, &format!("{at} tie"), &wanted, recorded);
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

/// The percentages of `tally` as velvet computes them from its figures
/// (`create_contest_result` in `packages/velvet/src/pipes/do_tally/tally.rs`
/// and `ContestResult::calculate_percentages` in `do_tally.rs`): the cast
/// votes over the census, the rest over the cast votes, and for a plurality
/// contest each candidate's votes over all the votes candidates received.
/// The explicit blank option's share (over the ballots) and instant-runoff
/// candidates' shares (over a weight the result does not publish) are left
/// out.
pub fn percentages(contest: &Contest, tally: &Tally) -> BTreeMap<String, f64> {
    let share = |part: u64, whole: u64| part as f64 * 100.0 / whole.max(1) as f64;
    let invalid = tally.invalid_explicit + tally.invalid_implicit;
    let blank = tally.blank_explicit + tally.blank_implicit;
    let mut found: BTreeMap<String, f64> = [
        (
            "percentage_total_votes",
            share(tally.total_votes, tally.census),
        ),
        (
            "percentage_total_valid_votes",
            share(tally.valid, tally.total_votes),
        ),
        (
            "percentage_total_invalid_votes",
            share(invalid, tally.total_votes),
        ),
        (
            "percentage_total_blank_votes",
            share(blank, tally.total_votes),
        ),
        (
            "percentage_blank_votes_explicit",
            share(tally.blank_explicit, tally.total_votes),
        ),
        (
            "percentage_blank_votes_implicit",
            share(tally.blank_implicit, tally.total_votes),
        ),
        (
            "percentage_invalid_votes_explicit",
            share(tally.invalid_explicit, tally.total_votes),
        ),
        (
            "percentage_invalid_votes_implicit",
            share(tally.invalid_implicit, tally.total_votes),
        ),
    ]
    .into_iter()
    .map(|(field, value)| (field.to_string(), value.clamp(0.0, 100.0)))
    .collect();
    if contest.algorithm == Algorithm::PluralityAtLarge {
        let counted: Vec<&String> = contest
            .ordinary()
            .into_iter()
            .filter_map(|index| contest.candidates.get(index))
            .map(|candidate| &candidate.name)
            .collect();
        let votes: u64 = counted
            .iter()
            .filter_map(|name| tally.candidates.get(*name))
            .sum();
        for name in counted {
            if let Some(count) = tally.candidates.get(name) {
                found.insert(
                    format!("candidate {name}"),
                    share(*count, votes).clamp(0.0, 100.0),
                );
            }
        }
    }
    found
}

/// The winning positions and percentages a result publishes agree with its
/// winners and its figures. Velvet's percentages are checked here; the
/// stack stores them divided by 100, and only its positions are read.
fn published(found: &mut Vec<String>, at: &str, contest: &Contest, tally: &Tally) {
    let shown = &tally.published;
    let wanted: Vec<u64> = (1..=tally.winners.len() as u64).collect();
    if !shown.positions.is_empty() && shown.positions != wanted {
        found.push(format!(
            "{at}: winning positions {:?} for {:?}, expected {wanted:?}",
            shown.positions, tally.winners
        ));
    }
    if shown.percentages.is_empty() {
        return;
    }
    for (field, value) in percentages(contest, tally) {
        let expected = micro_percent(value);
        match shown.percentages.get(&field) {
            // A millionth of a percent of rounding either way.
            Some(got) if got.abs_diff(expected) <= 1 => {}
            Some(got) => found.push(format!(
                "{at} {field}: {}%, expected {}% from its figures",
                *got as f64 / 1_000_000.0,
                expected as f64 / 1_000_000.0
            )),
            None => found.push(format!("{at}: no {field}")),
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
        let draw: Vec<Draw> = match &got.drawn {
            Some(drawn) if wanted.open_lot() => vec![round_draw(number + 1, wanted, drawn)],
            _ => Vec::new(),
        };
        draws_match(found, &at, &draw, &got.draws);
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
        if !wanted.open_lot() {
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
            // determine_winner_by_lot: the product records the tie and the
            // candidate it drew (tie_resolutions); the drawn candidate wins
            // the round and the rest of the tie goes.
            let tied = names(&wanted.by_lot);
            let drawn = got.drawn.as_deref().filter(|name| tied.contains(name));
            if names(&got.by_lot) != tied || drawn.is_none() {
                found.push(format!(
                    "{at}: a tie by lot among {:?}, but the product recorded a draw of {:?} among {:?}",
                    wanted.by_lot, got.drawn, got.by_lot
                ));
            }
            let mut settled = names(&got.eliminated);
            if let Some(drawn) = drawn {
                settled.insert(drawn);
            }
            if drawn.is_none() || got.winner.as_deref() != drawn || settled != tied {
                found.push(format!(
                    "{at}: the lot drew {:?} among {:?}, got winner {:?} and eliminated {:?}",
                    got.drawn, wanted.by_lot, got.winner, got.eliminated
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
            published(&mut found, at, contest, tally);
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
        // The published winners are the ones the product's own rounds elected:
        // the round's winner (a majority or the lot's draw), nobody while a
        // tie waits for an external procedure.
        let undecided = match result.rounds.last() {
            Some(last) if last.pending => {
                if !result.contest.winners.is_empty() {
                    found.push(format!(
                        "contest {name}: round {} waits for an external tie-break procedure, yet {:?} is published as elected",
                        result.rounds.len(),
                        result.contest.winners
                    ));
                }
                true
            }
            Some(last) => match &last.winner {
                Some(winner) => {
                    if result.contest.winners != [winner.clone()] {
                        let how = if last.by_lot.is_empty() {
                            String::new()
                        } else {
                            format!(" by lot among {:?}", last.by_lot)
                        };
                        found.push(format!(
                            "contest {name}: round {} elected {winner}{how}, but the published winners are {:?}",
                            result.rounds.len(),
                            result.contest.winners
                        ));
                    }
                    false
                }
                None => last.open_lot(),
            },
            None => false,
        };
        let ordinary = contest.ordinary().len() as u64;
        let seats = contest.seats.min(ordinary) as usize;
        for (at, tally) in &tallies {
            if tally.candidates.is_empty() || (undecided && *at == format!("contest {name}")) {
                continue;
            }
            // A tie left to an external procedure leaves its seats empty.
            let seats = match &tally.tie {
                Some(tie) if tie.pending => seats.saturating_sub(tie.seats as usize),
                Some(tie) if tie.drawn.is_empty() => {
                    found.push(format!(
                        "{at}: a tie among {:?} for {} seats is not settled: no draw is recorded",
                        tie.tied, tie.seats
                    ));
                    continue;
                }
                _ => seats,
            };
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
            if let Some(tie) = &tally.tie {
                seat_tie(&mut found, at, tally, tie);
            }
        }
    }
    found
}

/// A tie for the last seats is settled as its policy says: by lot, one
/// distinct tied candidate per seat, each elected; by an external procedure,
/// no tied candidate elected until it is resolved.
fn seat_tie(found: &mut Vec<String>, at: &str, tally: &Tally, tie: &SeatTie) {
    let tied = names(&tie.tied);
    let elected_tied: Vec<&String> = tally
        .winners
        .iter()
        .filter(|name| tied.contains(name.as_str()))
        .collect();
    if tie.pending {
        if !tie.drawn.is_empty() || !elected_tied.is_empty() {
            found.push(format!(
                "{at}: a tie among {:?} waits for an external procedure, yet {:?} of them are elected",
                tie.tied, elected_tied
            ));
        }
        return;
    }
    let drawn = names(&tie.drawn);
    if tie.drawn.len() as u64 != tie.seats
        || drawn.len() != tie.drawn.len()
        || !drawn.is_subset(&tied)
        || elected_tied.len() != tie.drawn.len()
        || !tie.drawn.iter().all(|name| tally.winners.contains(name))
    {
        found.push(format!(
            "{at}: a tie among {:?} for {} seats, the lot drew {:?} and {:?} are elected",
            tie.tied, tie.seats, tie.drawn, tally.winners
        ));
    }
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

    /// The reference count as a product that drew the first tied candidate
    /// of each tie by lot would report it.
    fn drawn_first(expected: &Count) -> Count {
        let mut actual = expected.clone();
        for contest in &mut actual.contests {
            let tallies = std::iter::once(&mut contest.contest)
                .chain(contest.areas.values_mut())
                .chain(contest.aggregates.values_mut());
            for tally in tallies {
                let Some(tie) = tally.tie.clone().filter(|tie| !tie.pending) else {
                    continue;
                };
                let drawn = tie.tied[..tie.seats as usize].to_vec();
                let product = Tally {
                    tie: Some(SeatTie {
                        draws: seat_tie_draws(&tie, &drawn),
                        drawn,
                        ..tie
                    }),
                    ..tally.clone()
                };
                *tally = settle_seats(tally, &product);
                if let Some(tie) = tally.tie.as_mut() {
                    tie.draws = seat_tie_draws(tie, &tie.drawn);
                }
            }
            let number = contest.rounds.len();
            let Some(last) = contest.rounds.last_mut().filter(|round| round.open_lot()) else {
                continue;
            };
            let first = last.by_lot[0].clone();
            last.eliminated = last.by_lot[1..].to_vec();
            last.winner = Some(first.clone());
            last.drawn = Some(first.clone());
            last.draws = vec![round_draw(number, last, &first)];
            contest.contest.winners = vec![first];
        }
        actual
    }

    #[test]
    fn the_reference_satisfies_every_invariant() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        for seed in 1..=150 {
            let election = generate(&plan, seed, "ovcs").expect("election");
            let expected = count(&election);
            let accepted = (election.ballots.len() - expected.refused.len()) as u64;
            // The reference leaves each lot open: only that is reported.
            let broken = invariants(&election, &expected, accepted, Scope::Core);
            assert!(
                broken
                    .iter()
                    .all(|line| line.contains("no draw is recorded")),
                "seed {seed}: {broken:?}"
            );
            let actual = drawn_first(&expected);
            let broken = invariants(&election, &actual, accepted, Scope::Core);
            assert!(broken.is_empty(), "seed {seed}: {broken:?}");
            let found = differences(&expected, &actual, Scope::Core);
            assert!(found.is_empty(), "seed {seed}: {found:?}");
        }
    }

    #[test]
    fn differences_and_broken_invariants_are_reported() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        let election = generate(&plan, 4, "ovcs").expect("election");
        let expected = count(&election);
        let mut actual = expected.clone();
        actual.contests[0].contest.valid += 1;
        let found = differences(&expected, &actual, Scope::Stack);
        assert_eq!(found.len(), 1, "{found:?}");
        let accepted = (election.ballots.len() - expected.refused.len()) as u64;
        assert!(!invariants(&election, &actual, accepted, Scope::Core).is_empty());
        let mut dropped = expected.clone();
        dropped.contests[0].contest.over_votes += 1;
        assert!(differences(&expected, &dropped, Scope::Stack).is_empty());
        assert_eq!(differences(&expected, &dropped, Scope::Core).len(), 1);
    }

    fn lot_round(tied: &[&str], drawn: &str, winner: &str, eliminated: &[&str]) -> Round {
        let mut round = Round {
            winner: Some(winner.to_string()),
            eliminated: eliminated.iter().map(|name| (*name).to_string()).collect(),
            by_lot: tied.iter().map(|name| (*name).to_string()).collect(),
            drawn: Some(drawn.to_string()),
            ..Round::default()
        };
        round.draws = vec![round_draw(1, &round, drawn)];
        round
    }

    #[test]
    fn a_tie_by_lot_accepts_the_drawn_winner_only() {
        let tied = vec!["Ada".to_string(), "Bo".to_string()];
        let expected = vec![Round {
            by_lot: tied.clone(),
            ..Round::default()
        }];
        let mut found = Vec::new();
        let both = ["Ada", "Bo"];
        rounds(
            &mut found,
            "Mayor",
            &expected,
            &[lot_round(&both, "Bo", "Bo", &["Ada"])],
        );
        rounds(
            &mut found,
            "Mayor",
            &expected,
            &[lot_round(&both, "Ada", "Ada", &["Bo"])],
        );
        assert!(found.is_empty(), "{found:?}");
        // Outside the tie, a winner other than the draw, or no recorded draw.
        rounds(
            &mut found,
            "Mayor",
            &expected,
            &[lot_round(&both, "Cy", "Cy", &["Ada"])],
        );
        assert!(!found.is_empty());
        found.clear();
        rounds(
            &mut found,
            "Mayor",
            &expected,
            &[lot_round(&both, "Bo", "Ada", &["Bo"])],
        );
        assert!(!found.is_empty());
        found.clear();
        let mut undrawn = lot_round(&both, "Bo", "Bo", &["Ada"]);
        undrawn.drawn = None;
        rounds(&mut found, "Mayor", &expected, &[undrawn]);
        assert!(!found.is_empty());
    }

    /// Seed 527653222699 drew a full tie of Bo and Cy decided by lot; the
    /// lot drew Cy in some runs, yet winners.json always said Bo (the first
    /// name among the tied counts) and the case passed.
    #[test]
    fn the_contest_must_elect_the_candidate_the_lot_drew() {
        let wanted = ContestCount {
            name: "Mayor".to_string(),
            rounds: vec![Round {
                by_lot: vec!["Bo".to_string(), "Cy".to_string()],
                ..Round::default()
            }],
            ..ContestCount::default()
        };
        let mut got = wanted.clone();
        got.rounds = vec![lot_round(&["Bo", "Cy"], "Cy", "Cy", &["Bo"])];
        got.contest.winners = vec!["Bo".to_string()];
        let expected = Count {
            refused: Vec::new(),
            contests: vec![wanted.clone()],
        };
        let mut actual = Count {
            refused: Vec::new(),
            contests: vec![got.clone()],
        };
        let found = differences(&expected, &actual, Scope::Core);
        assert!(
            found
                .iter()
                .any(|line| line.contains("winners: expected [\"Cy\"], got [\"Bo\"]")),
            "{found:?}"
        );
        actual.contests[0].contest.winners = vec!["Cy".to_string()];
        assert!(differences(&expected, &actual, Scope::Core).is_empty());
        // The same disagreement is an invariant of any count.
        assert_eq!(settled(&wanted, &got).winners, vec!["Cy"]);
    }

    /// Seed 161: a full tie waiting for an external procedure, round winner
    /// null, and winners.json still elected Ada.
    #[test]
    fn a_tie_waiting_for_an_external_procedure_publishes_no_winner() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        let mut election = generate(&plan, 4, "ovcs").expect("election");
        election.contests.truncate(1);
        let name = election.contests[0].name.clone();
        election.contests[0].algorithm = Algorithm::InstantRunoff;
        let pending = Round {
            pending: true,
            ..Round::default()
        };
        let mut actual = Count {
            refused: Vec::new(),
            contests: vec![ContestCount {
                name: name.clone(),
                rounds: vec![pending],
                ..ContestCount::default()
            }],
        };
        actual.contests[0].contest.winners = vec!["Ada".to_string()];
        let found = invariants(&election, &actual, 0, Scope::Stack);
        assert!(
            found
                .iter()
                .any(|line| line.contains("waits for an external tie-break procedure")),
            "{found:?}"
        );
        actual.contests[0].contest.winners.clear();
        let found = invariants(&election, &actual, 0, Scope::Stack);
        assert!(
            !found.iter().any(|line| line.contains("elected")),
            "{found:?}"
        );
    }

    /// Review F9: the winning positions and percentages velvet publishes
    /// were never read.
    #[test]
    fn published_positions_and_percentages_must_agree_with_the_figures() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        let (election, index) = (1..=200)
            .map(|seed| generate(&plan, seed, "ovcs").expect("election"))
            .find_map(|election| {
                let index = election.contests.iter().position(|contest| {
                    contest.algorithm == Algorithm::PluralityAtLarge && contest.seats > 1
                })?;
                Some((election, index))
            })
            .expect("a plurality contest of several seats");
        let expected = count(&election);
        let accepted = (election.ballots.len() - expected.refused.len()) as u64;
        let contest = &election.contests[index];
        let mut actual = drawn_first(&expected);
        let tally = &mut actual.contests[index].contest;
        tally.published.positions = (1..=tally.winners.len() as u64).collect();
        tally.published.percentages = percentages(contest, tally)
            .into_iter()
            .map(|(field, value)| (field, micro_percent(value)))
            .collect();
        let at = format!("contest {}", contest.name);
        let mine = |found: Vec<String>| -> Vec<String> {
            found
                .into_iter()
                .filter(|line| {
                    line.starts_with(&format!("{at}:"))
                        || line.starts_with(&format!("{at} percentage"))
                        || line.starts_with(&format!("{at} candidate"))
                })
                .collect()
        };
        assert!(mine(invariants(&election, &actual, accepted, Scope::Core)).is_empty());
        let mut wrong = actual.clone();
        let positions = &mut wrong.contests[index].contest.published.positions;
        if let Some(last) = positions.last_mut() {
            *last += 1;
        }
        let found = mine(invariants(&election, &wrong, accepted, Scope::Core));
        assert!(
            found.iter().any(|line| line.contains("winning positions")),
            "{found:?}"
        );
        let mut wrong = actual.clone();
        let shown = &mut wrong.contests[index].contest.published.percentages;
        *shown
            .get_mut("percentage_total_valid_votes")
            .expect("published") += 10;
        let candidate = contest.candidates[contest.ordinary()[0]].name.clone();
        *shown
            .get_mut(&format!("candidate {candidate}"))
            .expect("published") += 10;
        let found = mine(invariants(&election, &wrong, accepted, Scope::Core));
        assert_eq!(found.len(), 2, "{found:?}");
    }

    fn seat_tally(winners: &[&str], tie: Option<SeatTie>) -> Tally {
        Tally {
            candidates: [("Ada", 3), ("Bo", 2), ("Cy", 2), ("Di", 2)]
                .iter()
                .map(|(name, votes)| ((*name).to_string(), *votes))
                .collect(),
            winners: winners.iter().map(|name| (*name).to_string()).collect(),
            tie,
            ..Tally::default()
        }
    }

    fn three_way(seats: u64, pending: bool, drawn: &[&str]) -> Option<SeatTie> {
        Some(SeatTie {
            tied: vec!["Bo".into(), "Cy".into(), "Di".into()],
            seats,
            votes: 2,
            pending,
            drawn: drawn.iter().map(|name| (*name).to_string()).collect(),
            draws: Vec::new(),
        })
    }

    fn compared(expected: &Tally, actual: &Tally) -> Vec<String> {
        let mut found = Vec::new();
        tally(
            &mut found,
            "x",
            &settle_seats(expected, actual),
            actual,
            Scope::Core,
        );
        found
    }

    /// A tie for the last seats elects the candidates the product's lot drew,
    /// whatever their names; not a candidate outside the tie, not more or
    /// fewer than the seats, and nobody while an external procedure decides.
    #[test]
    fn a_tie_for_the_last_seats_accepts_the_drawn_candidates_only() {
        let expected = seat_tally(&["Ada"], three_way(2, false, &[]));
        let drawn = seat_tally(&["Ada", "Cy", "Di"], three_way(2, false, &["Di", "Cy"]));
        assert!(compared(&expected, &drawn).is_empty());
        let mut found = Vec::new();
        seat_tie(&mut found, "x", &drawn, drawn.tie.as_ref().unwrap());
        assert!(found.is_empty(), "{found:?}");
        // The alphabetical pick without a draw, a draw outside the tie, a
        // draw elected nowhere, one draw for two seats.
        for wrong in [
            seat_tally(&["Ada", "Bo", "Cy"], three_way(2, false, &[])),
            seat_tally(&["Ada", "Ada", "Cy"], three_way(2, false, &["Ada", "Cy"])),
            seat_tally(&["Ada", "Bo", "Cy"], three_way(2, false, &["Di", "Cy"])),
            seat_tally(&["Ada", "Cy"], three_way(2, false, &["Cy"])),
        ] {
            assert!(!compared(&expected, &wrong).is_empty(), "{wrong:?}");
        }
        let mut found = Vec::new();
        let elected_elsewhere =
            seat_tally(&["Ada", "Bo", "Cy"], three_way(2, false, &["Di", "Cy"]));
        seat_tie(
            &mut found,
            "x",
            &elected_elsewhere,
            elected_elsewhere.tie.as_ref().unwrap(),
        );
        assert_eq!(found.len(), 1, "{found:?}");
        // Left to an external procedure: the seats stay empty.
        let pending = seat_tally(&["Ada"], three_way(2, true, &[]));
        assert!(compared(&pending, &pending).is_empty());
        let mut found = Vec::new();
        seat_tie(&mut found, "x", &pending, pending.tie.as_ref().unwrap());
        assert!(found.is_empty(), "{found:?}");
        let filled = seat_tally(&["Ada", "Bo", "Cy"], three_way(2, true, &[]));
        assert!(!compared(&pending, &filled).is_empty());
        let mut found = Vec::new();
        seat_tie(&mut found, "x", &filled, filled.tie.as_ref().unwrap());
        assert_eq!(found.len(), 1, "{found:?}");
    }

    /// The seed-161 regression (`random-seeds.json`) and every seed whose
    /// count ties: the product elected the first name among the tied counts.
    #[test]
    fn electing_the_first_name_of_a_tie_is_reported() {
        let plan = Plan::load(&repository_root(), "ovcs").expect("plan");
        let mut checked = 0;
        for seed in 1..=150 {
            let election = generate(&plan, seed, "ovcs").expect("election");
            let expected = count(&election);
            let accepted = (election.ballots.len() - expected.refused.len()) as u64;
            for (index, contest) in expected.contests.iter().enumerate() {
                let Some(tie) = contest.contest.tie.as_ref() else {
                    continue;
                };
                // What mark-winners published before: the first names, no
                // tie recorded.
                let mut by_name = drawn_first(&expected);
                let tally = &mut by_name.contests[index].contest;
                tally.tie = None;
                if !tie.pending {
                    assert!(
                        !differences(&expected, &by_name, Scope::Core).is_empty(),
                        "seed {seed}"
                    );
                } else {
                    tally
                        .winners
                        .extend(tie.tied[..tie.seats as usize].iter().cloned());
                    let mut with_tie = by_name.clone();
                    with_tie.contests[index].contest.tie = Some(tie.clone());
                    assert!(!invariants(&election, &with_tie, accepted, Scope::Core).is_empty());
                    assert!(!differences(&expected, &by_name, Scope::Core).is_empty());
                }
                checked += 1;
            }
        }
        assert!(checked > 0, "no seed ties a plurality contest");
    }

    /// A recorded draw must be a draw of the reference's tie: naming a tied
    /// candidate is not enough when the draw was for other candidates, other
    /// votes, another round or other seats, or when the contest leaves the
    /// tie to an external procedure.
    #[test]
    fn a_draw_of_another_tie_is_reported_though_it_names_a_tied_candidate() {
        let expected = seat_tally(&["Ada"], three_way(2, false, &[]));
        let drawn: Vec<String> = vec!["Di".into(), "Cy".into()];
        let tie = three_way(2, false, &["Di", "Cy"]).unwrap();
        let right = seat_tie_draws(&tie, &drawn);
        let with = |draws: Vec<Draw>| Tally {
            tie: Some(SeatTie {
                draws,
                ..tie.clone()
            }),
            ..seat_tally(&["Ada", "Cy", "Di"], None)
        };
        let mut found = Vec::new();
        seat_draws(&mut found, "x", &expected, &with(right.clone()));
        assert!(found.is_empty(), "{found:?}");
        let changed: [fn(&mut Draw); 5] = [
            |draw| draw.votes += 1,
            |draw| draw.round = Some(1),
            |draw| draw.seats = 1,
            |draw| draw.tied.push("Ada".into()),
            |draw| draw.tied.retain(|name| name != "Bo"),
        ];
        for change in changed {
            let mut draws = right.clone();
            change(&mut draws[0]);
            let mut found = Vec::new();
            seat_draws(&mut found, "x", &expected, &with(draws));
            assert_eq!(found.len(), 1, "{found:?}");
        }
        // The second seat drawn again among all three, or one draw for two seats.
        let mut again = right.clone();
        again[1].tied = again[0].tied.clone();
        for draws in [again, right[..1].to_vec()] {
            let mut found = Vec::new();
            seat_draws(&mut found, "x", &expected, &with(draws));
            assert_eq!(found.len(), 1, "{found:?}");
        }
        // Left to an external procedure: no draw at all.
        let pending = seat_tally(&["Ada"], three_way(2, true, &[]));
        let mut found = Vec::new();
        seat_draws(&mut found, "x", &pending, &with(right.clone()));
        assert_eq!(found.len(), 1, "{found:?}");
        // A full instant-runoff tie: the round's draw, with its votes.
        let mut wanted = Round {
            by_lot: vec!["Ada".into(), "Bo".into()],
            ..Round::default()
        };
        wanted.wins.insert("Ada".into(), 3);
        wanted.wins.insert("Bo".into(), 3);
        let mut got = lot_round(&["Ada", "Bo"], "Bo", "Bo", &["Ada"]);
        got.wins = wanted.wins.clone();
        got.draws = vec![round_draw(1, &wanted, "Bo")];
        let mut found = Vec::new();
        rounds(&mut found, "Mayor", &[wanted.clone()], &[got.clone()]);
        assert!(found.is_empty(), "{found:?}");
        got.draws[0].votes = 2;
        let mut found = Vec::new();
        rounds(&mut found, "Mayor", &[wanted], &[got]);
        assert_eq!(found.len(), 1, "{found:?}");
    }
}
