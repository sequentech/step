// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A generated election: what a seed draws, in the one form the reference
//! count, the product runs, the shrinker and the failure record share.
//!
//! Candidates, areas and contests are referred to by their index. Every contest
//! is on every area's ballot, so a ballot holds one vote per contest, in
//! contest order.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The version of the record format (`random-election/<seed>.json`).
pub const VERSION: u32 = 1;

/// A closed list of levels, each written as the product writes it.
macro_rules! levels {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $($(#[$vdoc])* #[serde(rename = $text)] $variant),+
        }

        impl $name {
            /// Every level, in declaration order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The level as the product and the planning model write it.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }

            /// The level a text names.
            pub fn from_level(text: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|level| level.as_str() == text)
            }
        }
    };
}

levels! {
    /// The counting algorithms both product lines implement.
    Algorithm {
        /// One mark per seat, the most marks win.
        PluralityAtLarge = "plurality-at-large",
        /// One seat, ranked ballots, eliminations until a majority.
        InstantRunoff = "instant-runoff",
    }
}

levels! {
    /// `contest.presentation.invalid_vote_policy`.
    InvalidPolicy {
        /// Explicit invalid votes are allowed.
        Allowed = "allowed",
        /// Allowed with a warning.
        Warn = "warn",
        /// Allowed, warning on implicit and explicit invalid votes.
        WarnInvalidImplicitAndExplicit = "warn-invalid-implicit-and-explicit",
        /// No invalid vote may be cast.
        NotAllowed = "not-allowed",
        /// Marking the ballot invalid clears every other mark.
        AllowedWithExclusiveExplicit = "allowed-with-exclusive-explicit",
    }
}

levels! {
    /// `contest.presentation.over_vote_policy`.
    OverPolicy {
        /// Over-votes are allowed.
        Allowed = "allowed",
        /// Allowed with a message.
        AllowedWithMsg = "allowed-with-msg",
        /// Allowed with a message and an alert.
        AllowedWithMsgAndAlert = "allowed-with-msg-and-alert",
        /// The voting screen refuses an over-vote.
        NotAllowedWithMsgAndAlert = "not-allowed-with-msg-and-alert",
        /// The voting screen disables marks past the maximum.
        NotAllowedWithMsgAndDisable = "not-allowed-with-msg-and-disable",
    }
}

levels! {
    /// `contest.presentation.under_vote_policy`.
    UnderPolicy {
        /// Under-votes are allowed.
        Allowed = "allowed",
        /// Allowed with a warning.
        Warn = "warn",
        /// Warned only on review.
        WarnOnlyInReview = "warn-only-in-review",
        /// Warned with an alert.
        WarnAndAlert = "warn-and-alert",
        /// Warned and confirmed on review.
        WarnAndConfirmInReview = "warn-and-confirm-in-review",
    }
}

levels! {
    /// `contest.presentation.blank_vote_policy`.
    BlankPolicy {
        /// Blank votes are allowed.
        Allowed = "allowed",
        /// Allowed with a warning.
        Warn = "warn",
        /// Warned only on review.
        WarnOnlyInReview = "warn-only-in-review",
        /// No blank vote may be cast.
        NotAllowed = "not-allowed",
    }
}

levels! {
    /// `duplicated_rank_policy` and `preference_gaps_policy` of a ranked contest.
    RankPolicy {
        /// Allowed after a warning and a dialog.
        AllowedWarnAndDialog = "allowed-warn-and-dialog",
        /// Refused by the voting screen.
        NotAllowedWarnAndDialog = "not-allowed-warn-and-dialog",
    }
}

levels! {
    /// `contest.tally_configuration.tie_breaking_policy`.
    TieBreaking {
        /// A full tie is decided by lot.
        Random = "random",
        /// A full tie waits for an external procedure.
        ExternalProcedure = "external-procedure",
    }
}

levels! {
    /// The channel of a paper tally sheet.
    Channel {
        /// Paper ballots.
        Paper = "PAPER",
        /// Postal ballots.
        Postal = "POSTAL",
        /// In-person ballots.
        InPerson = "IN_PERSON",
    }
}

levels! {
    /// The review status of a paper tally sheet.
    SheetStatus {
        /// Not reviewed yet.
        Pending = "PENDING",
        /// Approved: the only status the tally counts.
        Approved = "APPROVED",
        /// Disapproved.
        Disapproved = "DISAPPROVED",
    }
}

levels! {
    /// What a candidate stands for.
    CandidateKind {
        /// A person.
        Ordinary = "ordinary",
        /// The explicit blank option (`presentation.is_explicit_blank`).
        ExplicitBlank = "explicit-blank",
        /// A write-in line (`presentation.is_write_in`, with the contest's
        /// `presentation.allow_writeins`): the voter writes a name, and the
        /// count adds the line's marks as it does a person's, whatever is
        /// written (velvet has no write-in rule of its own).
        WriteIn = "write-in",
    }
}

impl CandidateKind {
    /// Whether votes for it are counted for it and it can be elected: a
    /// person or a write-in line, not the explicit blank option.
    pub fn counts(self) -> bool {
        self != Self::ExplicitBlank
    }
}

/// One generated election.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Election {
    /// [`VERSION`].
    pub version: u32,
    /// The seed that drew it.
    pub seed: u64,
    /// The product line it was drawn for.
    pub product: String,
    /// The planning-model factors that shaped it, `battery.factor` to level.
    pub factors: BTreeMap<String, String>,
    /// The areas; a parent comes before its children.
    pub areas: Vec<Area>,
    /// The contests, each on every area's ballot.
    pub contests: Vec<Contest>,
    /// The voters' ballots, in casting order.
    pub ballots: Vec<Ballot>,
    /// Paper tally sheets.
    pub sheets: Vec<Sheet>,
}

/// An area of the election.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    /// Its name, unique in the election.
    pub name: String,
    /// The index of its parent area.
    pub parent: Option<usize>,
    /// `area.annotations.weight`, when set.
    pub weight: Option<u64>,
    /// Registered voters of the area who do not vote.
    pub abstentions: u64,
}

/// The contest's voting screen and tie policies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policies {
    /// Invalid votes.
    pub invalid: InvalidPolicy,
    /// Over-votes.
    pub over: OverPolicy,
    /// Under-votes.
    pub under: UnderPolicy,
    /// Blank votes.
    pub blank: BlankPolicy,
    /// Two candidates ranked the same.
    pub duplicates: RankPolicy,
    /// A ranking that skips a position.
    pub gaps: RankPolicy,
    /// A full instant-runoff tie.
    pub tie_breaking: TieBreaking,
}

impl Default for Policies {
    fn default() -> Self {
        Self {
            invalid: InvalidPolicy::Allowed,
            over: OverPolicy::Allowed,
            under: UnderPolicy::Allowed,
            blank: BlankPolicy::Allowed,
            duplicates: RankPolicy::AllowedWarnAndDialog,
            gaps: RankPolicy::AllowedWarnAndDialog,
            tie_breaking: TieBreaking::Random,
        }
    }
}

/// A contest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contest {
    /// Its name, unique in the election.
    pub name: String,
    /// How it is counted.
    pub algorithm: Algorithm,
    /// `winning_candidates_num`.
    pub seats: u64,
    /// `min_votes`.
    pub min_votes: u64,
    /// `max_votes`.
    pub max_votes: u64,
    /// The candidates, with at most one explicit blank option.
    pub candidates: Vec<Candidate>,
    /// Voting screen and tie policies.
    pub policies: Policies,
}

impl Contest {
    /// The indices of the candidates that can be voted for and elected:
    /// people and write-in lines.
    pub fn ordinary(&self) -> Vec<usize> {
        self.candidates
            .iter()
            .enumerate()
            .filter(|(_, candidate)| candidate.kind.counts())
            .map(|(index, _)| index)
            .collect()
    }

    /// Whether the contest has a write-in line.
    pub fn writes_in(&self) -> bool {
        self.candidates
            .iter()
            .any(|candidate| candidate.kind == CandidateKind::WriteIn)
    }

    /// The index of the explicit blank option.
    pub fn explicit_blank(&self) -> Option<usize> {
        self.candidates
            .iter()
            .position(|candidate| candidate.kind == CandidateKind::ExplicitBlank)
    }
}

/// A candidate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    /// Its name, unique in the contest.
    pub name: String,
    /// Person or explicit blank option.
    pub kind: CandidateKind,
}

/// One voter's ballot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ballot {
    /// The voter's area.
    pub area: usize,
    /// One vote per contest, in contest order.
    pub votes: Vec<Vote>,
}

/// What the voter marked in one contest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vote {
    /// The voter marked the contest invalid.
    pub explicit_invalid: bool,
    /// The marked candidates.
    pub marks: Vec<Mark>,
    /// What the voter wrote on each marked write-in line, by candidate index.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub write_ins: BTreeMap<usize, String>,
}

/// One mark: a candidate and its position (0 for every plurality mark, the
/// rank from 0 for a ranked contest).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    /// The candidate's index.
    pub candidate: usize,
    /// The position.
    pub position: u64,
}

/// A paper tally sheet of one contest in one area.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sheet {
    /// The contest's index.
    pub contest: usize,
    /// The area's index.
    pub area: usize,
    /// The channel.
    pub channel: Channel,
    /// Its review status; only approved sheets are counted.
    pub status: SheetStatus,
    /// Votes per candidate, in candidate order (0 for the explicit blank option).
    pub votes: Vec<u64>,
    /// Blank votes.
    pub blank: u64,
    /// Explicit invalid votes.
    pub invalid_explicit: u64,
    /// Implicit invalid votes.
    pub invalid_implicit: u64,
}

impl Sheet {
    /// `total_valid_votes`: the candidates' votes and the blank votes.
    pub fn valid(&self) -> u64 {
        self.votes.iter().sum::<u64>() + self.blank
    }

    /// `total_votes`: valid and invalid votes.
    pub fn total(&self) -> u64 {
        self.valid() + self.invalid_explicit + self.invalid_implicit
    }
}

impl Election {
    /// Structural problems that would make the election meaningless to count:
    /// the generator never draws one, and the shrinker keeps only elections
    /// without any.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.areas.is_empty() {
            problems.push("no area".to_string());
        }
        if self.contests.is_empty() {
            problems.push("no contest".to_string());
        }
        for (index, area) in self.areas.iter().enumerate() {
            if area.parent.is_some_and(|parent| parent >= index) {
                problems.push(format!("area {} comes before its parent", area.name));
            }
            if area.weight == Some(0) {
                problems.push(format!("area {} weighs nothing", area.name));
            }
        }
        for contest in &self.contests {
            let ordinary = contest.ordinary().len() as u64;
            let blanks = contest.candidates.len() as u64 - ordinary;
            if ordinary < 2 || blanks > 1 {
                problems.push(format!("contest {} needs two candidates", contest.name));
            }
            if contest.seats == 0 || contest.seats >= ordinary.max(1) {
                problems.push(format!("contest {} elects too many", contest.name));
            }
            if contest.max_votes == 0 || contest.min_votes > contest.max_votes {
                problems.push(format!("contest {} limits are inconsistent", contest.name));
            }
            // A ranked contest elects one and ranks two candidates or more;
            // the ballot codec gives each rank a digit below max_votes + 1,
            // so no rank can reach max_votes.
            if contest.algorithm == Algorithm::InstantRunoff
                && (contest.seats != 1
                    || blanks > 0
                    || contest.max_votes < 2
                    || contest.max_votes > ordinary)
            {
                problems.push(format!("ranked contest {} is malformed", contest.name));
            }
        }
        for (number, ballot) in self.ballots.iter().enumerate() {
            if ballot.area >= self.areas.len() || ballot.votes.len() != self.contests.len() {
                problems.push(format!("ballot {number} does not fit the election"));
                continue;
            }
            for (vote, contest) in ballot.votes.iter().zip(&self.contests) {
                if vote.marks.iter().any(|mark| {
                    mark.candidate >= contest.candidates.len()
                        || mark.position >= contest.max_votes.max(1)
                }) {
                    problems.push(format!(
                        "ballot {number} marks outside contest {}",
                        contest.name
                    ));
                }
            }
        }
        for sheet in &self.sheets {
            let fits = self
                .contests
                .get(sheet.contest)
                .is_some_and(|contest| contest.candidates.len() == sheet.votes.len());
            if !fits || sheet.area >= self.areas.len() {
                problems.push("a tally sheet does not fit the election".to_string());
            }
        }
        problems
    }

    /// The weight velvet gives an area's ballots: its weight, else 1
    /// (`AreaAnnotations::get_weight`, `packages/sequent-core/src/ballot.rs`).
    pub fn weight(&self, area: usize) -> u64 {
        self.areas
            .get(area)
            .and_then(|area| area.weight)
            .unwrap_or(1)
    }

    /// Whether `area` is `ancestor` or below it.
    pub fn within(&self, area: usize, ancestor: usize) -> bool {
        let mut current = Some(area);
        while let Some(index) = current {
            if index == ancestor {
                return true;
            }
            current = self.areas.get(index).and_then(|area| area.parent);
        }
        false
    }

    /// The areas with a child area.
    pub fn parents(&self) -> Vec<usize> {
        (0..self.areas.len())
            .filter(|index| self.areas.iter().any(|area| area.parent == Some(*index)))
            .collect()
    }
}
