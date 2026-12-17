// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The reference count: what the product should report for a generated
//! election, worked out here from the election alone, without the product's
//! decoding or counting code.
//!
//! Each rule names the product code it restates. The rules are the same on
//! both product lines for the elections the generator draws (no write-ins,
//! disabled candidates or declined ballots).

use super::lot::Draw;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::model::{
    Algorithm, Ballot, BlankPolicy, Contest, Election, InvalidPolicy, OverPolicy, RankPolicy,
    SheetStatus, TieBreaking, Vote,
};

/// How the count classifies one vote (`classify_ballot`,
/// `packages/velvet/src/pipes/do_tally/counting_algorithm/utils.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Class {
    /// Counted for its candidates.
    Valid,
    /// Only the explicit blank option.
    ExplicitBlank,
    /// Nothing marked.
    ImplicitBlank,
    /// Marked invalid by the voter.
    ExplicitInvalid,
    /// Invalid by the contest's rules.
    ImplicitInvalid,
}

/// A decoding error (`decode_from_raw_ballot`,
/// `packages/sequent-core/src/ballot_codec/raw_ballot.rs`, and the checks of
/// `packages/sequent-core/src/ballot_codec/checker.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Error {
    /// `errors.explicit.notAllowed`: marked invalid where the policy forbids it.
    ExplicitNotAllowed,
    /// `errors.implicit.selectedMax`.
    SelectedMax,
    /// `errors.implicit.selectedMin`.
    SelectedMin,
    /// `errors.implicit.blankVote` under `not-allowed`.
    BlankNotAllowed,
    /// `errors.implicit.duplicatedPosition`.
    DuplicatedPosition,
    /// `errors.implicit.preferenceOrderWithGaps`.
    PreferenceGaps,
}

/// What the product makes of one vote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Judged {
    /// The decoding errors.
    pub errors: Vec<Error>,
    /// How the count classifies it.
    pub class: Class,
    /// The voting screen keeps the voter from going on.
    pub blocks: bool,
    /// Ordinary candidates marked or ranked.
    pub marked: u64,
}

/// Judges one vote of `contest`.
pub fn judge(contest: &Contest, vote: &Vote) -> Judged {
    let blank_option = contest.explicit_blank();
    let blank_marked = vote
        .marks
        .iter()
        .any(|mark| Some(mark.candidate) == blank_option);
    let marked = vote
        .marks
        .iter()
        .filter(|mark| Some(mark.candidate) != blank_option)
        .count() as u64;
    let policies = &contest.policies;
    // `num_selected_with_markers` counts the invalid and blank markers as selections.
    let markers = marked + u64::from(vote.explicit_invalid) + u64::from(blank_marked);
    let mut errors = Vec::new();
    // check_invalid_vote_policy
    if vote.explicit_invalid && policies.invalid == InvalidPolicy::NotAllowed {
        errors.push(Error::ExplicitNotAllowed);
    }
    // check_over_vote_policy: an over-vote is an error whatever the policy.
    if markers > contest.max_votes {
        errors.push(Error::SelectedMax);
    }
    // check_min_vote_policy
    if markers < contest.min_votes {
        errors.push(Error::SelectedMin);
    }
    // check_blank_vote_policy: an error only under not-allowed, an alert otherwise.
    if markers == 0 && !vote.explicit_invalid && policies.blank == BlankPolicy::NotAllowed {
        errors.push(Error::BlankNotAllowed);
    }
    // validate_preferencial_order (plaintext.rs) with check_duplicated_rank_policy
    // and check_preference_gaps_policy: errors under both levels.
    if contest.algorithm == Algorithm::InstantRunoff {
        let mut positions: Vec<u64> = vote.marks.iter().map(|mark| mark.position).collect();
        positions.sort_unstable();
        let before = positions.len();
        positions.dedup();
        if positions.len() != before {
            errors.push(Error::DuplicatedPosition);
        }
        if positions
            .iter()
            .enumerate()
            .any(|(rank, position)| *position != rank as u64)
        {
            errors.push(Error::PreferenceGaps);
        }
    }
    // DecodedVoteContest::is_invalid, then classify_ballot.
    let class = if vote.explicit_invalid {
        Class::ExplicitInvalid
    } else if !errors.is_empty() || (blank_marked && marked > 0) {
        Class::ImplicitInvalid
    } else if blank_marked {
        Class::ExplicitBlank
    } else if marked == 0 {
        Class::ImplicitBlank
    } else {
        Class::Valid
    };
    // check_voting_not_allowed_next_util
    // (`packages/sequent-core/src/util/voting_screen.rs`): its selections are the
    // decoded choices at position 0 (every plurality mark, the explicit blank
    // option included; the first ranks) and the invalid marker.
    let first = vote.marks.iter().filter(|mark| mark.position == 0).count() as u64;
    let selections = first + u64::from(vote.explicit_invalid);
    let blocks = errors.contains(&Error::ExplicitNotAllowed)
        || (!errors.is_empty() && policies.invalid == InvalidPolicy::NotAllowed)
        || (selections == 0 && policies.blank == BlankPolicy::NotAllowed)
        || (selections > contest.max_votes
            && policies.over == OverPolicy::NotAllowedWithMsgAndAlert)
        || (errors.contains(&Error::DuplicatedPosition)
            && policies.duplicates == RankPolicy::NotAllowedWarnAndDialog)
        || (errors.contains(&Error::PreferenceGaps)
            && policies.gaps == RankPolicy::NotAllowedWarnAndDialog);
    Judged {
        errors,
        class,
        blocks,
        marked,
    }
}

/// Whether the voting screen keeps the voter from casting the ballot: one
/// contest is enough (`votable_contests(..).any(..)`).
pub fn refused(election: &Election, ballot: &Ballot) -> bool {
    ballot
        .votes
        .iter()
        .zip(&election.contests)
        .any(|(vote, contest)| judge(contest, vote).blocks)
}

/// The figures of one contest result (`ContestResult`,
/// `packages/velvet/src/pipes/do_tally/do_tally.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    /// Registered voters.
    pub census: u64,
    /// Electronic ballots counted (`extended_metrics.total_ballots`).
    pub ballots: u64,
    /// `total_votes`: valid and invalid.
    pub total_votes: u64,
    /// `total_valid_votes`, blank votes included.
    pub valid: u64,
    /// `invalid_votes.explicit`.
    pub invalid_explicit: u64,
    /// `invalid_votes.implicit`.
    pub invalid_implicit: u64,
    /// `blank_votes.explicit`.
    pub blank_explicit: u64,
    /// `blank_votes.implicit`.
    pub blank_implicit: u64,
    /// `extended_metrics.over_votes`.
    pub over_votes: u64,
    /// `extended_metrics.under_votes`.
    pub under_votes: u64,
    /// `extended_metrics.votes_actually`.
    pub votes_actually: u64,
    /// `extended_metrics.expected_votes`.
    pub expected_votes: u64,
    /// Votes per candidate name; empty where the scope skips candidate results.
    pub candidates: BTreeMap<String, u64>,
    /// The elected candidates in winning order (`MarkWinners::get_winners`).
    /// In the reference, a tie for the last seats elects only the candidates
    /// above it: who of the tied gets the seats is the product's lot's or the
    /// external procedure's ([`super::check::settle_seats`]).
    pub winners: Vec<String>,
    /// A tie for the last seats of a count (`tie_break` of the result).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tie: Option<SeatTie>,
    /// What only the product publishes; the reference leaves it empty, so
    /// [`super::check::differences`] skips it and
    /// [`super::check::invariants`] checks it against the other figures.
    #[serde(default, skip_serializing_if = "Published::is_empty")]
    pub published: Published,
}

/// Candidates tying for the last seats of a count, more of them than seats
/// left (`TieBreak`, `packages/velvet/src/pipes/do_tally/tie_break.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatTie {
    /// The tied candidates, sorted.
    pub tied: Vec<String>,
    /// The seats they share.
    pub seats: u64,
    /// The votes each has.
    pub votes: u64,
    /// The contest leaves ties to an external procedure: the seats stay
    /// empty until it is resolved (`pending_tie_resolution`).
    pub pending: bool,
    /// The product's count only: the tied candidates its lot drew, in the
    /// order of the draws (`elected_candidate_ids`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawn: Vec<String>,
    /// The product's count only: the draws its lot record names
    /// (`tie_break.lot`), which [`super::check::differences`] binds to the
    /// reference's tie.
    #[serde(skip)]
    pub draws: Vec<Draw>,
}

/// The winning positions and percentages a result publishes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Published {
    /// The `winning_position` of each elected candidate, in winning order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub positions: Vec<u64>,
    /// The percentages of the result, in millionths of a percent, by the
    /// result's field name (`percentage_total_votes` ...) or
    /// `candidate <name>` for a candidate's `percentage_votes`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub percentages: BTreeMap<String, u64>,
}

impl Published {
    /// Nothing published, as in the reference's count.
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty() && self.percentages.is_empty()
    }
}

/// A percentage in the unit of [`Published::percentages`].
pub fn micro_percent(percent: f64) -> u64 {
    // The percentages are in [0, 100] (velvet clamps them).
    (percent.clamp(0.0, 100.0) * 1_000_000.0).round() as u64
}

impl Tally {
    fn add(&mut self, other: &Tally) {
        self.census += other.census;
        self.ballots += other.ballots;
        self.total_votes += other.total_votes;
        self.valid += other.valid;
        self.invalid_explicit += other.invalid_explicit;
        self.invalid_implicit += other.invalid_implicit;
        self.blank_explicit += other.blank_explicit;
        self.blank_implicit += other.blank_implicit;
        self.over_votes += other.over_votes;
        self.under_votes += other.under_votes;
        self.votes_actually += other.votes_actually;
        self.expected_votes += other.expected_votes;
        for (name, votes) in &other.candidates {
            *self.candidates.entry(name.clone()).or_default() += votes;
        }
    }
}

/// One instant-runoff round (`Round`,
/// `packages/velvet/src/pipes/do_tally/counting_algorithm/instant_runoff.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Round {
    /// Weighted first active choices of the candidates active in the round.
    pub wins: BTreeMap<String, u64>,
    /// The round's winner, if any.
    pub winner: Option<String>,
    /// Candidates eliminated in the round.
    pub eliminated: Vec<String>,
    /// Ballots exhausted so far.
    pub exhausted: u64,
    /// The candidates of a full tie settled by lot. In the reference the
    /// winner is left open: it is whichever of them the product's lot drew.
    /// In the product's count, the tied candidates its recorded resolution
    /// names (`tie_resolutions`, method `Random`).
    pub by_lot: Vec<String>,
    /// The product's count only: the candidate its recorded lot drew
    /// (`resolved_by_candidate_id` of the round's `Random` resolution).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn: Option<String>,
    /// A full tie left to an external procedure.
    pub pending: bool,
    /// The product's count only: the draws its lot record names for the
    /// round (`process_results.lot`), which [`super::check::differences`]
    /// binds to the reference's tie.
    #[serde(skip)]
    pub draws: Vec<Draw>,
}

impl Round {
    /// A full tie the reference leaves to the product's lot.
    pub fn open_lot(&self) -> bool {
        self.winner.is_none() && !self.by_lot.is_empty()
    }
}

/// The reference results of one contest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContestCount {
    /// The contest's name.
    pub name: String,
    /// The contest result.
    pub contest: Tally,
    /// Each area's own result, by area name.
    pub areas: BTreeMap<String, Tally>,
    /// Each parent area's result with its children (`area__ID/aggregate`).
    pub aggregates: BTreeMap<String, Tally>,
    /// The instant-runoff rounds.
    pub rounds: Vec<Round>,
}

/// The reference results of a whole election.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Count {
    /// Ballots the voting screen refuses, by index; they are never cast.
    pub refused: Vec<usize>,
    /// One per contest.
    pub contests: Vec<ContestCount>,
}

/// Counts `election` as the product should.
pub fn count(election: &Election) -> Count {
    let refused: Vec<usize> = election
        .ballots
        .iter()
        .enumerate()
        .filter(|(_, ballot)| refused(election, ballot))
        .map(|(index, _)| index)
        .collect();
    let cast: Vec<&Ballot> = election
        .ballots
        .iter()
        .enumerate()
        .filter(|(index, _)| !refused.contains(index))
        .map(|(_, ballot)| ballot)
        .collect();
    let census: Vec<u64> = (0..election.areas.len())
        .map(|area| {
            let voters = election.ballots.iter().filter(|b| b.area == area).count() as u64;
            voters + election.areas.get(area).map_or(0, |area| area.abstentions)
        })
        .collect();
    let contests = election
        .contests
        .iter()
        .enumerate()
        .map(|(index, contest)| count_contest(election, index, contest, &cast, &census))
        .collect();
    Count { refused, contests }
}

/// The votes of one contest, with each ballot's area.
fn votes_in<'a>(cast: &[&'a Ballot], contest: usize) -> Vec<(usize, &'a Vote)> {
    cast.iter()
        .filter_map(|ballot| ballot.votes.get(contest).map(|vote| (ballot.area, vote)))
        .collect()
}

fn count_contest(
    election: &Election,
    index: usize,
    contest: &Contest,
    cast: &[&Ballot],
    census: &[u64],
) -> ContestCount {
    let votes = votes_in(cast, index);
    let plurality = contest.algorithm == Algorithm::PluralityAtLarge;
    let sheets_in = |area: &dyn Fn(usize) -> bool| -> Tally {
        let mut tally = Tally::default();
        for sheet in &election.sheets {
            // Only approved sheets reach the count (windmill's tally filter).
            if sheet.contest == index && sheet.status == SheetStatus::Approved && area(sheet.area) {
                tally.add(&sheet_tally(contest, sheet));
            }
        }
        tally
    };
    // Each area: ProcessBallotsAll for plurality, SkipCandidateResults for
    // instant-runoff (`get_default_tally_operation_for_area`), then its sheets.
    let mut areas = BTreeMap::new();
    let mut area_ballots = Tally::default();
    for (area_index, area) in election.areas.iter().enumerate() {
        let mut tally = ballots_tally(
            election,
            contest,
            votes.iter().filter(|(at, _)| *at == area_index),
            plurality,
        );
        tally.census = census.get(area_index).copied().unwrap_or(0);
        area_ballots.add(&tally);
        tally.add(&sheets_in(&|at| at == area_index));
        (tally.winners, tally.tie) = winners(contest, &tally.candidates);
        areas.insert(area.name.clone(), tally);
    }
    // A parent's aggregate: its subtree's ballots, with the parent's area
    // operation and each area's weight, and the subtree's sheets
    // (`do_tally.rs`, `get_all_children` includes the area itself).
    let mut aggregates = BTreeMap::new();
    for parent in election.parents() {
        let mut tally = ballots_tally(
            election,
            contest,
            votes.iter().filter(|(at, _)| election.within(*at, parent)),
            plurality,
        );
        tally.census = (0..election.areas.len())
            .filter(|area| election.within(*area, parent))
            .filter_map(|area| census.get(area))
            .sum();
        tally.add(&sheets_in(&|at| election.within(at, parent)));
        (tally.winners, tally.tie) = winners(contest, &tally.candidates);
        if let Some(area) = election.areas.get(parent) {
            aggregates.insert(area.name.clone(), tally);
        }
    }
    // The contest: AggregateResults of the areas' ballot results for
    // plurality, ProcessBallotsAll over every area for instant-runoff; then
    // every sheet.
    let (mut total, rounds) = if plurality {
        (area_ballots, Vec::new())
    } else {
        let mut tally = ballots_tally(election, contest, votes.iter(), false);
        tally.census = census.iter().sum();
        let rounds = runoff(election, contest, &votes);
        tally.candidates = contest
            .candidates
            .iter()
            .map(|candidate| {
                let wins = rounds
                    .last()
                    .and_then(|round| round.wins.get(&candidate.name))
                    .copied()
                    .unwrap_or(0);
                (candidate.name.clone(), wins)
            })
            .collect();
        (tally, rounds)
    };
    total.add(&sheets_in(&|_| true));
    if plurality {
        (total.winners, total.tie) = winners(contest, &total.candidates);
    } else {
        total.winners = runoff_winners(&rounds);
    }
    ContestCount {
        name: contest.name.clone(),
        contest: total,
        areas,
        aggregates,
        rounds,
    }
}

/// The ballots' figures (`PluralityAtLarge::process_ballots`,
/// `BallotsStatus::initialize_ballots_status`, `update_extended_metrics`).
fn ballots_tally<'a>(
    election: &Election,
    contest: &Contest,
    votes: impl Iterator<Item = &'a (usize, &'a Vote)>,
    with_candidates: bool,
) -> Tally {
    let mut tally = Tally::default();
    if with_candidates {
        tally.candidates = contest
            .candidates
            .iter()
            .map(|candidate| (candidate.name.clone(), 0))
            .collect();
    }
    for (area, vote) in votes {
        let judged = judge(contest, vote);
        tally.ballots += 1;
        match judged.class {
            Class::ExplicitInvalid => tally.invalid_explicit += 1,
            Class::ImplicitInvalid => tally.invalid_implicit += 1,
            Class::ExplicitBlank => tally.blank_explicit += 1,
            Class::ImplicitBlank => tally.blank_implicit += 1,
            Class::Valid => {
                if with_candidates {
                    for mark in &vote.marks {
                        if let Some(candidate) = contest.candidates.get(mark.candidate) {
                            *tally.candidates.entry(candidate.name.clone()).or_default() +=
                                election.weight(*area);
                        }
                    }
                }
            }
        }
        // update_extended_metrics: the explicit blank option is not a vote.
        let max = contest.max_votes;
        tally.under_votes += max.saturating_sub(judged.marked);
        tally.over_votes += judged.marked.saturating_sub(max);
        if (contest.min_votes..=max).contains(&judged.marked) {
            tally.votes_actually += judged.marked;
        }
        tally.expected_votes += max;
    }
    tally.valid = tally.ballots - tally.invalid_explicit - tally.invalid_implicit;
    tally.total_votes = tally.ballots;
    // create_candidate_results: the explicit blank option shows the explicit
    // blank votes, unweighted.
    if let Some(blank) = contest
        .explicit_blank()
        .and_then(|index| contest.candidates.get(index))
    {
        if with_candidates {
            tally
                .candidates
                .insert(blank.name.clone(), tally.blank_explicit);
        }
    }
    tally
}

/// A paper sheet's figures (`process_tally_sheet`,
/// `packages/velvet/src/pipes/do_tally/tally.rs`): its blank votes are
/// implicit and its candidate votes are not weighted.
fn sheet_tally(contest: &Contest, sheet: &super::model::Sheet) -> Tally {
    let mut tally = Tally {
        total_votes: sheet.total(),
        valid: sheet.valid(),
        invalid_explicit: sheet.invalid_explicit,
        invalid_implicit: sheet.invalid_implicit,
        blank_implicit: sheet.blank,
        ..Tally::default()
    };
    for (candidate, votes) in contest.candidates.iter().zip(&sheet.votes) {
        if candidate.kind.counts() {
            tally.candidates.insert(candidate.name.clone(), *votes);
        }
    }
    tally
}

/// The seats of a count (`tie_break::seat_cut` and `decide`,
/// `packages/velvet/src/pipes/do_tally/tie_break.rs`, as
/// `MarkWinners::get_winners` publishes them): the explicit blank option never
/// wins, a write-in line can; more votes first, then the name; as many as the
/// contest elects, even with no votes. When more candidates tie for the last
/// seats than there are seats left, the candidates above the tie are elected
/// and the tie is returned: the contest's policy settles it, a lot the
/// reference cannot know or an external procedure that leaves the seats
/// empty.
pub fn winners(
    contest: &Contest,
    candidates: &BTreeMap<String, u64>,
) -> (Vec<String>, Option<SeatTie>) {
    let mut ranked: Vec<(&String, u64)> = contest
        .candidates
        .iter()
        .filter(|candidate| candidate.kind.counts())
        .filter_map(|candidate| {
            candidates
                .get(&candidate.name)
                .map(|votes| (&candidate.name, *votes))
        })
        .collect();
    ranked.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(right.0)));
    let seats = usize::try_from(contest.seats).unwrap_or(usize::MAX);
    if seats == 0 || ranked.len() <= seats || ranked[seats].1 < ranked[seats - 1].1 {
        let elected = ranked.into_iter().take(seats);
        return (elected.map(|(name, _)| name.clone()).collect(), None);
    }
    let votes = ranked[seats - 1].1;
    let elected: Vec<String> = ranked
        .iter()
        .filter(|(_, count)| *count > votes)
        .map(|(name, _)| (*name).clone())
        .collect();
    let mut tied: Vec<String> = ranked
        .iter()
        .filter(|(_, count)| *count == votes)
        .map(|(name, _)| (*name).clone())
        .collect();
    tied.sort();
    let tie = SeatTie {
        tied,
        seats: (seats - elected.len()) as u64,
        votes,
        pending: contest.policies.tie_breaking == TieBreaking::ExternalProcedure,
        drawn: Vec::new(),
        draws: Vec::new(),
    };
    (elected, Some(tie))
}

/// The elected candidate of an instant-runoff contest, from its rounds rather
/// than from the last round's counts: the round's majority winner; nobody for
/// a full tie, whose winner the product's lot decides
/// ([`super::check::differences`] takes it from the product's recorded draw)
/// or an external procedure has yet to decide (no winner is published and
/// the tally pauses,
/// `docs/docusaurus/docs/07-developers/07-velvet/05-instant-runoff.md`, Winner Tie).
pub fn runoff_winners(rounds: &[Round]) -> Vec<String> {
    rounds
        .last()
        .and_then(|round| round.winner.clone())
        .into_iter()
        .collect()
}

/// The instant-runoff rounds (`RunoffStatus::run`).
fn runoff(election: &Election, contest: &Contest, votes: &[(usize, &Vote)]) -> Vec<Round> {
    // Each valid ballot's ranking, best first, with its area's weight.
    let rankings: Vec<(Vec<usize>, u64)> = votes
        .iter()
        .filter(|(_, vote)| judge(contest, vote).class == Class::Valid)
        .map(|(area, vote)| {
            let mut marks = vote.marks.clone();
            marks.sort_by_key(|mark| mark.position);
            (
                marks.iter().map(|mark| mark.candidate).collect(),
                election.weight(*area),
            )
        })
        .collect();
    let mut active: Vec<usize> = (0..contest.candidates.len()).collect();
    let mut exhausted = vec![false; rankings.len()];
    let mut exhausted_count = 0;
    let mut history: Vec<BTreeMap<usize, u64>> = Vec::new();
    let mut rounds = Vec::new();
    let name = |index: &usize| {
        contest
            .candidates
            .get(*index)
            .map_or_else(String::new, |candidate| candidate.name.clone())
    };
    // `max_rounds` bounds the loop: at least one candidate goes per round.
    for _ in 0..=contest.candidates.len() + 1 {
        let mut wins: BTreeMap<usize, u64> = active.iter().map(|index| (*index, 0)).collect();
        let mut active_weight = 0;
        for ((ranking, weight), gone) in rankings.iter().zip(exhausted.iter_mut()) {
            if *gone {
                continue;
            }
            match ranking.iter().find(|candidate| active.contains(candidate)) {
                Some(first) => {
                    *wins.entry(*first).or_default() += weight;
                    active_weight += weight;
                }
                None => {
                    *gone = true;
                    exhausted_count += 1;
                }
            }
        }
        let mut round = Round {
            wins: wins
                .iter()
                .map(|(index, votes)| (name(index), *votes))
                .collect(),
            exhausted: exhausted_count,
            ..Round::default()
        };
        let most = wins.values().copied().max().unwrap_or(0);
        if most > active_weight / 2 {
            round.winner = wins
                .iter()
                .find(|(_, votes)| **votes == most)
                .map(|(index, _)| name(index));
            rounds.push(round);
            break;
        }
        let least = wins.values().copied().min().unwrap_or(0);
        let tied: Vec<usize> = wins
            .iter()
            .filter(|(_, votes)| **votes == least)
            .map(|(index, _)| *index)
            .collect();
        // find_single_candidate_to_eliminate: earlier rounds, latest first,
        // narrow the tie to their fewest votes.
        let mut losers = tied.clone();
        if losers.len() > 1 {
            for previous in history.iter().rev() {
                let fewest = losers
                    .iter()
                    .filter_map(|index| previous.get(index))
                    .copied()
                    .min()
                    .unwrap_or(0);
                losers.retain(|index| previous.get(index) == Some(&fewest));
                if losers.len() == 1 {
                    break;
                }
            }
        }
        history.push(wins.clone());
        if losers.len() < active.len() {
            active.retain(|index| !losers.contains(index));
            round.eliminated = losers.iter().map(name).collect();
            rounds.push(round);
            continue;
        }
        // A full tie: determine_winner_by_lot or by_external_procedure.
        match contest.policies.tie_breaking {
            TieBreaking::Random => round.by_lot = tied.iter().map(name).collect(),
            TieBreaking::ExternalProcedure => round.pending = true,
        }
        rounds.push(round);
        break;
    }
    rounds
}

#[cfg(test)]
mod tests {
    use super::super::model::{Area, Candidate, CandidateKind, Mark, Policies, Sheet, VERSION};
    use super::*;

    fn candidates(names: &[&str]) -> Vec<Candidate> {
        names
            .iter()
            .map(|name| Candidate {
                name: (*name).to_string(),
                kind: if *name == "Blank" {
                    CandidateKind::ExplicitBlank
                } else {
                    CandidateKind::Ordinary
                },
            })
            .collect()
    }

    fn contest(algorithm: Algorithm, names: &[&str], seats: u64, max_votes: u64) -> Contest {
        Contest {
            name: "Mayor".to_string(),
            algorithm,
            seats,
            min_votes: 0,
            max_votes,
            candidates: candidates(names),
            policies: Policies::default(),
        }
    }

    fn area(name: &str, weight: Option<u64>) -> Area {
        Area {
            name: name.to_string(),
            parent: None,
            weight,
            abstentions: 0,
        }
    }

    fn election(contest: Contest, areas: Vec<Area>, ballots: Vec<(usize, Vote)>) -> Election {
        Election {
            version: VERSION,
            seed: 0,
            product: "ovcs".to_string(),
            factors: BTreeMap::new(),
            areas,
            contests: vec![contest],
            ballots: ballots
                .into_iter()
                .map(|(area, vote)| Ballot {
                    area,
                    votes: vec![vote],
                })
                .collect(),
            sheets: Vec::new(),
        }
    }

    fn marks(candidates: &[usize]) -> Vote {
        Vote {
            explicit_invalid: false,
            marks: candidates
                .iter()
                .map(|candidate| Mark {
                    candidate: *candidate,
                    position: 0,
                })
                .collect(),
            ..Vote::default()
        }
    }

    fn ranks(candidates: &[usize]) -> Vote {
        Vote {
            explicit_invalid: false,
            marks: candidates
                .iter()
                .enumerate()
                .map(|(position, candidate)| Mark {
                    candidate: *candidate,
                    position: position as u64,
                })
                .collect(),
            ..Vote::default()
        }
    }

    fn invalid() -> Vote {
        Vote {
            explicit_invalid: true,
            marks: Vec::new(),
            ..Vote::default()
        }
    }

    fn named(pairs: &[(&str, u64)]) -> BTreeMap<String, u64> {
        pairs
            .iter()
            .map(|(name, votes)| ((*name).to_string(), *votes))
            .collect()
    }

    #[test]
    fn plurality_counts_marks_blanks_and_invalid_votes() {
        // Ada, Bo, Cy, explicit blank; two seats, two marks.
        let contest = contest(
            Algorithm::PluralityAtLarge,
            &["Ada", "Bo", "Cy", "Blank"],
            2,
            2,
        );
        let ballots = vec![
            (0, marks(&[0, 1])),
            (0, marks(&[0])),
            (0, marks(&[2])),
            (0, marks(&[])),
            (0, marks(&[3])),
            (0, marks(&[0, 3])),
            (0, marks(&[0, 1, 2])),
            (0, invalid()),
        ];
        let count = count(&election(contest, vec![area("North", None)], ballots));
        let total = &count.contests[0].contest;
        assert!(count.refused.is_empty());
        assert_eq!(
            (total.ballots, total.total_votes, total.valid),
            (8, 8, 5),
            "valid votes include both blanks"
        );
        assert_eq!((total.blank_explicit, total.blank_implicit), (1, 1));
        // The marked blank option with Ada, and the over-vote.
        assert_eq!((total.invalid_explicit, total.invalid_implicit), (1, 2));
        assert_eq!(
            total.candidates,
            named(&[("Ada", 2), ("Bo", 1), ("Cy", 1), ("Blank", 1)])
        );
        // Bo and Cy tie with one vote for the second seat: the lot settles it,
        // not the name.
        assert_eq!(total.winners, vec!["Ada"]);
        assert_eq!(
            total.tie,
            Some(SeatTie {
                tied: vec!["Bo".to_string(), "Cy".to_string()],
                seats: 1,
                votes: 1,
                pending: false,
                drawn: Vec::new(),
                draws: Vec::new(),
            })
        );
        // Under-votes: 0+1+1+2+2+1+0+2; the over-vote marks one too many.
        assert_eq!((total.under_votes, total.over_votes), (9, 1));
        assert_eq!(total.expected_votes, 16);
    }

    #[test]
    fn area_weights_multiply_candidate_votes_but_not_ballots() {
        let contest = contest(Algorithm::PluralityAtLarge, &["Ada", "Bo", "Cy"], 1, 1);
        let ballots = vec![
            (0, marks(&[0])),
            (1, marks(&[1])),
            (1, marks(&[1])),
            (0, marks(&[])),
        ];
        let areas = vec![area("North", Some(5)), area("South", Some(2))];
        let count = count(&election(contest, areas, ballots));
        let result = &count.contests[0];
        assert_eq!(result.contest.candidates["Ada"], 5);
        assert_eq!(result.contest.candidates["Bo"], 4);
        assert_eq!(result.contest.total_votes, 4);
        assert_eq!(result.contest.winners, vec!["Ada"]);
        assert_eq!(result.areas["South"].candidates["Bo"], 4);
        assert_eq!(result.areas["North"].blank_implicit, 1);
    }

    #[test]
    fn approved_sheets_add_unweighted_votes_and_implicit_blanks() {
        let contest = contest(Algorithm::PluralityAtLarge, &["Ada", "Bo", "Cy"], 1, 1);
        let parent = area("Region", Some(3));
        let mut child = area("North", Some(2));
        child.parent = Some(0);
        let mut election = election(contest, vec![parent, child], vec![(1, marks(&[2]))]);
        let sheet = |area, status| Sheet {
            contest: 0,
            area,
            channel: super::super::model::Channel::Paper,
            status,
            votes: vec![4, 1, 0],
            blank: 2,
            invalid_explicit: 1,
            invalid_implicit: 0,
        };
        election.sheets = vec![
            sheet(1, SheetStatus::Approved),
            sheet(0, SheetStatus::Pending),
        ];
        let count = count(&election);
        let result = &count.contests[0];
        assert_eq!(
            result.contest.candidates,
            named(&[("Ada", 4), ("Bo", 1), ("Cy", 2)])
        );
        assert_eq!(result.contest.total_votes, 1 + 8);
        assert_eq!(result.contest.valid, 1 + 7);
        assert_eq!(result.contest.blank_implicit, 2);
        assert_eq!(result.contest.ballots, 1);
        assert_eq!(result.areas["North"].total_votes, 9);
        assert_eq!(result.areas["Region"].total_votes, 0);
        assert_eq!(result.aggregates["Region"].candidates["Ada"], 4);
        assert_eq!(result.aggregates["Region"].total_votes, 9);
    }

    #[test]
    fn instant_runoff_transfers_until_a_majority() {
        let contest = contest(Algorithm::InstantRunoff, &["Ada", "Bo", "Cy"], 1, 3);
        let ballots = vec![
            (0, ranks(&[0, 1])),
            (0, ranks(&[0])),
            (0, ranks(&[1, 0])),
            (0, ranks(&[1])),
            (0, ranks(&[2, 1])),
        ];
        let count = count(&election(contest, vec![area("North", None)], ballots));
        let result = &count.contests[0];
        assert_eq!(result.rounds.len(), 2);
        assert_eq!(
            result.rounds[0].wins,
            named(&[("Ada", 2), ("Bo", 2), ("Cy", 1)])
        );
        assert_eq!(result.rounds[0].eliminated, vec!["Cy"]);
        assert_eq!(result.rounds[1].winner.as_deref(), Some("Bo"));
        assert_eq!(
            result.contest.candidates,
            named(&[("Ada", 2), ("Bo", 3), ("Cy", 0)])
        );
        assert_eq!(result.contest.winners, vec!["Bo"]);
        assert!(result.areas["North"].candidates.is_empty());
    }

    #[test]
    fn instant_runoff_exhausts_rankings_and_looks_back_to_break_a_tie() {
        let contest = contest(Algorithm::InstantRunoff, &["Ada", "Bo", "Cy", "Di"], 1, 4);
        // Round 1: Ada 3, Bo 2, Cy 2, Di 1; Di goes, its ballot is exhausted.
        // Round 2: Ada 3, Bo 2, Cy 2 tie for fewest with the same past: both go.
        let ballots = vec![
            (0, ranks(&[0])),
            (0, ranks(&[0])),
            (0, ranks(&[0])),
            (0, ranks(&[1])),
            (0, ranks(&[1])),
            (0, ranks(&[2])),
            (0, ranks(&[2])),
            (0, ranks(&[3])),
        ];
        let count = count(&election(contest, vec![area("North", None)], ballots));
        let rounds = &count.contests[0].rounds;
        assert_eq!(rounds[0].eliminated, vec!["Di"]);
        assert_eq!(rounds[1].exhausted, 1);
        assert_eq!(rounds[1].eliminated, vec!["Bo", "Cy"]);
        assert_eq!(rounds[2].exhausted, 5);
        assert_eq!(rounds[2].winner.as_deref(), Some("Ada"));
    }

    #[test]
    fn instant_runoff_history_separates_a_tie() {
        let contest = contest(Algorithm::InstantRunoff, &["Ada", "Bo", "Cy", "Di"], 1, 4);
        // Round 1: Ada 4, Bo 3, Cy 2, Di 1; Di's vote goes to Cy.
        // Round 2: Ada 4, Bo 3, Cy 3: Bo and Cy tie, Cy had fewer in round 1.
        let mut ballots = vec![(0, ranks(&[3, 2]))];
        ballots.extend((0..4).map(|_| (0, ranks(&[0]))));
        ballots.extend((0..3).map(|_| (0, ranks(&[1]))));
        ballots.extend((0..2).map(|_| (0, ranks(&[2]))));
        let count = count(&election(contest, vec![area("North", None)], ballots));
        let rounds = &count.contests[0].rounds;
        assert_eq!(rounds[1].wins, named(&[("Ada", 4), ("Bo", 3), ("Cy", 3)]));
        assert_eq!(rounds[1].eliminated, vec!["Cy"]);
        assert_eq!(rounds[2].winner.as_deref(), Some("Ada"));
    }

    #[test]
    fn a_full_tie_goes_to_lot_or_waits_for_an_external_procedure() {
        let mut tied = contest(Algorithm::InstantRunoff, &["Ada", "Bo", "Cy"], 1, 3);
        let ballots = vec![(0, ranks(&[0])), (0, ranks(&[1])), (0, ranks(&[2]))];
        let by_lot = count(&election(
            tied.clone(),
            vec![area("North", None)],
            ballots.clone(),
        ));
        let round = &by_lot.contests[0].rounds[0];
        assert_eq!(round.by_lot, vec!["Ada", "Bo", "Cy"]);
        assert_eq!(round.winner, None);
        assert!(round.open_lot());
        // Not the first name among the tied counts: the lot decides, so the
        // reference leaves the seat to the product's recorded draw.
        assert!(by_lot.contests[0].contest.winners.is_empty());
        tied.policies.tie_breaking = TieBreaking::ExternalProcedure;
        let pending = count(&election(tied, vec![area("North", None)], ballots));
        assert!(pending.contests[0].rounds[0].pending);
        // A tie waiting for an external procedure elects nobody yet.
        assert!(pending.contests[0].contest.winners.is_empty());
    }

    #[test]
    fn instant_runoff_weights_ballots_by_area() {
        let contest = contest(Algorithm::InstantRunoff, &["Ada", "Bo", "Cy"], 1, 3);
        let ballots = vec![
            (0, ranks(&[0])),
            (1, ranks(&[1])),
            (1, ranks(&[1])),
            (1, ranks(&[2, 0])),
        ];
        let areas = vec![area("North", Some(4)), area("South", Some(1))];
        let count = count(&election(contest, areas, ballots));
        // Round 1: Ada 4 of 7 is a majority.
        let rounds = &count.contests[0].rounds;
        assert_eq!(rounds.len(), 1);
        assert_eq!(rounds[0].winner.as_deref(), Some("Ada"));
    }

    #[test]
    fn no_valid_ranking_is_a_full_tie_at_zero() {
        let contest = contest(Algorithm::InstantRunoff, &["Ada", "Bo", "Cy"], 1, 3);
        let count = count(&election(
            contest,
            vec![area("North", None)],
            vec![(0, invalid())],
        ));
        let result = &count.contests[0];
        assert_eq!(result.rounds[0].by_lot.len(), 3);
        assert!(result.contest.winners.is_empty());
        assert_eq!(result.contest.invalid_explicit, 1);
    }

    #[test]
    fn policies_decide_which_votes_are_refused_and_which_are_invalid() {
        let mut ranked = contest(Algorithm::InstantRunoff, &["Ada", "Bo", "Cy"], 1, 3);
        let gap = Vote {
            explicit_invalid: false,
            marks: vec![
                Mark {
                    candidate: 0,
                    position: 0,
                },
                Mark {
                    candidate: 1,
                    position: 2,
                },
            ],
            ..Vote::default()
        };
        let judged = judge(&ranked, &gap);
        assert_eq!(judged.class, Class::ImplicitInvalid);
        assert_eq!(judged.errors, vec![Error::PreferenceGaps]);
        assert!(!judged.blocks);
        ranked.policies.gaps = RankPolicy::NotAllowedWarnAndDialog;
        assert!(judge(&ranked, &gap).blocks);

        let mut plurality = contest(Algorithm::PluralityAtLarge, &["Ada", "Bo", "Cy"], 1, 1);
        assert_eq!(judge(&plurality, &invalid()).class, Class::ExplicitInvalid);
        plurality.policies.invalid = InvalidPolicy::NotAllowed;
        assert!(judge(&plurality, &invalid()).blocks);
        // Any error blocks under not-allowed, an over-vote included.
        assert!(judge(&plurality, &marks(&[0, 1])).blocks);
        plurality.policies.invalid = InvalidPolicy::Allowed;
        assert!(!judge(&plurality, &marks(&[0, 1])).blocks);
        plurality.policies.over = OverPolicy::NotAllowedWithMsgAndAlert;
        assert!(judge(&plurality, &marks(&[0, 1])).blocks);
        // A blank vote under a minimum of one is invalid, refused only when blank votes are.
        plurality.min_votes = 1;
        assert_eq!(judge(&plurality, &marks(&[])).class, Class::ImplicitInvalid);
        assert!(!judge(&plurality, &marks(&[])).blocks);
        plurality.policies.blank = BlankPolicy::NotAllowed;
        assert!(judge(&plurality, &marks(&[])).blocks);
        // Marking the contest invalid is a selection for the blank rule.
        assert!(!judge(&plurality, &invalid()).blocks);
    }

    #[test]
    fn a_refused_ballot_is_not_counted_in_any_contest() {
        let mut contest = contest(Algorithm::PluralityAtLarge, &["Ada", "Bo", "Cy"], 1, 1);
        contest.policies.blank = BlankPolicy::NotAllowed;
        let ballots = vec![(0, marks(&[0])), (0, marks(&[]))];
        let mut abstaining = area("North", None);
        abstaining.abstentions = 2;
        let count = count(&election(contest, vec![abstaining], ballots));
        assert_eq!(count.refused, vec![1]);
        assert_eq!(count.contests[0].contest.total_votes, 1);
        assert_eq!(count.contests[0].contest.census, 4);
    }
}
