// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Lots drawn to settle ties, reproducibly and on the record.
//!
//! A tally draws every lot from one 32-byte seed: the seed the tally's input
//! gives (the do-tally pipe's `lot_seed`, which replays a recorded tally), or
//! else one taken from the operating system's CSPRNG when the tally runs, so
//! nobody can know a lot before the tally. Each draw has its own stream, keyed
//! by the seed, the contest (the scope) and the tie itself: the round, the
//! tied candidates' votes and the tied candidates sorted by id. So a draw does
//! not depend on the order velvet computes results in (it is parallel), on the
//! order ballots arrived in, or on any other draw, and the same tie draws the
//! same candidate wherever it appears in one tally (a one-area contest and its
//! area). Every draw is recorded with the result ([`LotRecord`]): the seed, the
//! scope, the result and, for each draw, the contest, the round, the votes,
//! the seats the tie shares and the one the draw fills, the tied candidates in
//! that order, the index drawn and the candidate at that index.
//!
//! A tally can carry the draws of an earlier tally of the same election
//! ([`LotTie`], the do-tally pipe's `carried_ties`): a tie identical to one the
//! earlier tally settled by lot (the same result, that is the contest, an area,
//! an area's aggregate, a tally sheet or a breakdown; the same round, votes,
//! seats and tied candidates) keeps the candidates drawn then, and its draws
//! are recorded with where they come from ([`LotOrigin`]: the seed that drew
//! them and the tally that did). Every other tie is drawn from the tally's own
//! seed, never from an earlier one, so nobody can work out a new draw from a
//! published seed. A carried tie must replay from its origin's seed, or the
//! tally refuses it ([`LotBook::new`]). The do-tally output records the seed,
//! the ties carried in and every tie the tally settled by lot
//! ([`LotSeedRecord`], `lot.json`): the seed and the carried ties replay the
//! tally, and the settled ties are what a later tally carries.
//!
//! Every record names the algorithm that drew it ([`LotAlgorithm`]), and
//! velvet redoes a draw by the algorithm its record names: a tally draws its
//! own ties by the current one, [`LOT_ALGORITHM`], and replays a tie carried
//! from an earlier tally, or checks an earlier record, by the one that drew
//! it. So velvet keeps every algorithm it ever recorded: a later algorithm is
//! a new [`LotAlgorithm`] variant, with a new name, made the current one,
//! while the earlier ones stay and keep drawing exactly as before (their
//! names and draws are pinned by tests), or a rerun of a tally session that
//! holds their ties could no longer replay them. A name velvet does not know
//! is an error, never a draw by another algorithm.
//!
//! The algorithm `velvet-lot-v1:sha256-chacha20-rejection`
//! ([`LotAlgorithm::V1`]) is fully specified so an auditor can redo a draw
//! without velvet:
//! - the draw's key is SHA-256 of: the algorithm name, a zero byte, the 32
//!   seed bytes, the scope, a zero byte, the round in decimal (empty for none),
//!   a zero byte, the votes in decimal, a zero byte, and each tied candidate's
//!   id followed by a zero byte (text in UTF-8);
//! - the stream is ChaCha20 with that key, nonce zero (`rand_chacha`'s
//!   `ChaCha20Rng::from_seed`), read as little-endian 64-bit words;
//! - among `n` tied candidates the draw takes the stream's words `w` in turn,
//!   skips those above `u64::MAX - (2^64 mod n)` (so every index is equally
//!   likely), and picks index `w mod n` of the candidates sorted by id;
//! - a tie for several seats is drawn once per seat, each draw among the tied
//!   candidates the earlier draws left.

use rand::TryRngCore;
use rand_chacha::rand_core::{RngCore, SeedableRng};
use rand_chacha::ChaCha20Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::sync::{Arc, Mutex};

/// A draw procedure velvet recorded, by the name it records. Velvet never
/// drops one (see the module's documentation): a new procedure is a new
/// variant, and [`LotAlgorithm::CURRENT`] names the one fresh draws use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LotAlgorithm {
    /// SHA-256 keyed ChaCha20 with rejection sampling (the module's
    /// documentation).
    V1,
}

impl LotAlgorithm {
    /// The procedure a tally draws its own ties by.
    pub const CURRENT: LotAlgorithm = LotAlgorithm::V1;
    /// Every procedure velvet ever recorded, each of which it replays.
    pub const ALL: [LotAlgorithm; 1] = [LotAlgorithm::V1];

    /// The name the procedure is recorded by: never changed once recorded.
    pub const fn name(self) -> &'static str {
        match self {
            LotAlgorithm::V1 => "velvet-lot-v1:sha256-chacha20-rejection",
        }
    }

    /// The procedure a record names. An unknown name is an error.
    pub fn from_name(name: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|algorithm| algorithm.name() == name)
            .ok_or_else(|| format!("Unknown lot algorithm {name:?}"))
    }

    /// The index this procedure draws from `seed` in `scope` among `sorted`
    /// (not empty), each with `vote_count` votes in `round`.
    fn draw(
        self,
        seed: &LotSeed,
        scope: &str,
        round: Option<u64>,
        vote_count: u64,
        sorted: &[String],
    ) -> u64 {
        match self {
            LotAlgorithm::V1 => {
                let mut rng = tie_stream_v1(seed, scope, round, vote_count, sorted);
                index_below(&mut rng, sorted.len() as u64)
            }
        }
    }
}

/// The name of the draw procedure a tally draws its own ties by, recorded
/// with every draw ([`LotAlgorithm::CURRENT`]).
pub const LOT_ALGORITHM: &str = LotAlgorithm::CURRENT.name();
/// Seed length in bytes.
pub const LOT_SEED_BYTES: usize = 32;
/// The file in the do-tally output that records the tally's seed and ties.
pub const OUTPUT_LOT_FILE: &str = "lot.json";

/// The seed every lot of a tally is drawn from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct LotSeed([u8; LOT_SEED_BYTES]);

impl LotSeed {
    /// A seed from the operating system's CSPRNG.
    pub fn from_os() -> Result<Self, String> {
        let mut bytes = [0u8; LOT_SEED_BYTES];
        rand::rngs::OsRng
            .try_fill_bytes(&mut bytes)
            .map_err(|error| {
                format!("Cannot read a lot seed from the operating system: {error}")
            })?;
        Ok(Self(bytes))
    }

    /// A seed from its 64 hexadecimal digits.
    pub fn from_hex(text: &str) -> Result<Self, String> {
        let bytes = hex::decode(text.trim())
            .map_err(|error| format!("The lot seed is not hexadecimal: {error}"))?;
        let bytes: [u8; LOT_SEED_BYTES] = bytes.try_into().map_err(|bytes: Vec<u8>| {
            format!(
                "The lot seed has {} bytes, not {LOT_SEED_BYTES}",
                bytes.len()
            )
        })?;
        Ok(Self(bytes))
    }

    /// The seed in 64 lowercase hexadecimal digits.
    pub fn to_hex(self) -> String {
        hex::encode(self.0)
    }

    pub fn bytes(&self) -> &[u8; LOT_SEED_BYTES] {
        &self.0
    }

    /// The draws of the contest `scope` names, from this seed alone (no tie
    /// carried from an earlier tally); the result is the scope.
    pub fn stream(&self, scope: impl Into<String>) -> Lot {
        let scope = scope.into();
        Arc::new(LotBook::fresh(*self)).stream(scope.clone(), scope)
    }

    /// Where a draw from this seed comes from.
    pub fn origin(&self) -> LotOrigin {
        LotOrigin {
            algorithm: LOT_ALGORITHM.to_string(),
            seed: self.to_hex(),
            results: None,
        }
    }
}

impl fmt::Debug for LotSeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LotSeed({})", self.to_hex())
    }
}

impl Serialize for LotSeed {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for LotSeed {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        LotSeed::from_hex(&text).map_err(serde::de::Error::custom)
    }
}

/// Where a tie's draws were drawn: the seed and the tally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LotOrigin {
    pub algorithm: String,
    /// The seed that drew them, 64 hexadecimal digits.
    pub seed: String,
    /// The tally that drew them, as the caller of velvet names it (windmill:
    /// the results event). None in the tally that drew them, whose caller
    /// knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<String>,
}

fn one() -> u64 {
    1
}

/// One draw: who was tied, which index the stream gave and whom it chose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LotDraw {
    /// The draw's position among the result's draws, from 0.
    pub draw_index: u64,
    pub contest_id: String,
    /// The instant-runoff round (from 1); none for a tie for the last seats
    /// of a count.
    #[serde(default)]
    pub round: Option<u64>,
    /// The votes of each tied candidate.
    #[serde(default)]
    pub vote_count: u64,
    /// The seats the tie shares: 1 for an instant-runoff tie.
    #[serde(default = "one")]
    pub seats: u64,
    /// The seat of the tie this draw fills, from 0.
    #[serde(default)]
    pub seat: u64,
    /// The tied candidates the draw is among, sorted by id: the list the
    /// index points into (for a later seat, those the earlier draws left).
    pub tied_candidate_ids: Vec<String>,
    pub chosen_index: u64,
    pub chosen_candidate_id: String,
    /// For a draw carried from an earlier tally: where it was drawn. None
    /// for a draw from the record's own seed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carried_from: Option<LotOrigin>,
}

/// The draws of one result, with what is needed to redo them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LotRecord {
    #[serde(default)]
    pub algorithm: String,
    /// The tally's seed, 64 hexadecimal digits.
    #[serde(default)]
    pub seed: String,
    /// The contest the draws belong to (`election__ID/contest__ID`).
    #[serde(default)]
    pub scope: String,
    /// The result the draws were made for: its folder under the do-tally
    /// output (the scope, or a folder in it).
    #[serde(default)]
    pub result: String,
    #[serde(default)]
    pub draws: Vec<LotDraw>,
}

/// A tie settled by lot, as a later tally of the same election carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LotTie {
    /// The lot scope the draws were made in (the contest's).
    pub scope: String,
    /// The result the tie is in (as [`LotRecord::result`]).
    pub result: String,
    pub contest_id: String,
    /// The instant-runoff round; none for a tie for the last seats.
    #[serde(default)]
    pub round: Option<u64>,
    pub vote_count: u64,
    pub seats: u64,
    /// The tied candidates, sorted by id.
    pub tied_candidate_ids: Vec<String>,
    /// The candidates drawn, one per seat in the order drawn.
    pub chosen_candidate_ids: Vec<String>,
    /// Where they were drawn.
    pub origin: LotOrigin,
}

impl LotTie {
    /// Whether `other` is the same tie: the same result, round, votes,
    /// seats and tied candidates.
    pub fn same_tie(&self, other: &LotTie) -> bool {
        self.scope == other.scope
            && self.result == other.result
            && self.contest_id == other.contest_id
            && self.round == other.round
            && self.vote_count == other.vote_count
            && self.seats == other.seats
            && self.tied_candidate_ids == other.tied_candidate_ids
    }

    /// The tie's draws as its origin's seed made them.
    pub fn record(&self) -> Result<LotRecord, String> {
        let mut remaining = self.tied_candidate_ids.clone();
        let mut draws = Vec::new();
        for (seat, chosen) in self.chosen_candidate_ids.iter().enumerate() {
            let chosen_index = remaining
                .iter()
                .position(|id| id == chosen)
                .ok_or_else(|| format!("{chosen:?} is not among the tied candidates left"))?;
            draws.push(LotDraw {
                draw_index: seat as u64,
                contest_id: self.contest_id.clone(),
                round: self.round,
                vote_count: self.vote_count,
                seats: self.seats,
                seat: seat as u64,
                tied_candidate_ids: remaining.clone(),
                chosen_index: chosen_index as u64,
                chosen_candidate_id: chosen.clone(),
                carried_from: None,
            });
            remaining.remove(chosen_index);
        }
        Ok(LotRecord {
            algorithm: self.origin.algorithm.clone(),
            seed: self.origin.seed.clone(),
            scope: self.scope.clone(),
            result: self.result.clone(),
            draws,
        })
    }

    /// Why the tie cannot be carried: not one drawn candidate per seat among
    /// the sorted tied candidates, or draws its origin's seed does not make.
    pub fn check(&self) -> Result<(), String> {
        let mut sorted = self.tied_candidate_ids.clone();
        sorted.sort();
        sorted.dedup();
        let wrong = if sorted != self.tied_candidate_ids || sorted.is_empty() {
            Some("its tied candidates are not sorted and distinct".to_string())
        } else if self.seats == 0
            || self.seats > sorted.len() as u64
            || self.chosen_candidate_ids.len() as u64 != self.seats
        {
            Some(format!(
                "it does not draw one of {} tied candidates for each of {} seats",
                sorted.len(),
                self.seats
            ))
        } else {
            match self.record().and_then(|record| replays(&record)) {
                Ok(true) => None,
                Ok(false) => Some(format!(
                    "its draws are not the ones seed {} draws",
                    self.origin.seed
                )),
                Err(error) => Some(error),
            }
        };
        match wrong {
            Some(reason) => Err(format!(
                "The carried tie of {} among {:?} in {}: {reason}",
                self.contest_id, self.tied_candidate_ids, self.result
            )),
            None => Ok(()),
        }
    }
}

/// What the do-tally pipe records about the tally's lots (`lot.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LotSeedRecord {
    pub algorithm: String,
    pub seed: LotSeed,
    /// `config` when the tally's input gave the seed, `os` when velvet drew it.
    pub source: String,
    /// The ties the tally's input carried from earlier tallies (the do-tally
    /// pipe's `carried_ties`). With the seed, they replay the tally.
    #[serde(default)]
    pub carried_ties: Vec<LotTie>,
    /// Every tie the tally settled by lot, drawn or carried: what a later
    /// tally of the election carries.
    #[serde(default)]
    pub ties: Vec<LotTie>,
}

/// A tally's seed, the ties it carries and the ties it settled by lot.
#[derive(Debug)]
pub struct LotBook {
    seed: LotSeed,
    carried: Vec<LotTie>,
    settled: Mutex<Vec<LotTie>>,
}

impl LotBook {
    /// The lots of a tally drawn from `seed` that carries `carried`. Refuses
    /// a carried tie that does not replay from its origin's seed, and two
    /// different draws for the same tie.
    pub fn new(seed: LotSeed, carried: Vec<LotTie>) -> Result<Self, String> {
        let mut kept: Vec<LotTie> = Vec::new();
        for tie in carried {
            tie.check()?;
            match kept.iter().find(|known| known.same_tie(&tie)) {
                Some(known) if known.chosen_candidate_ids != tie.chosen_candidate_ids => {
                    return Err(format!(
                        "Two carried ties of {} among {:?} in {} drew {:?} and {:?}",
                        tie.contest_id,
                        tie.tied_candidate_ids,
                        tie.result,
                        known.chosen_candidate_ids,
                        tie.chosen_candidate_ids
                    ));
                }
                Some(_) => {}
                None => kept.push(tie),
            }
        }
        Ok(Self {
            seed,
            carried: kept,
            settled: Mutex::new(Vec::new()),
        })
    }

    /// The lots of a tally drawn from `seed` alone.
    pub fn fresh(seed: LotSeed) -> Self {
        Self {
            seed,
            carried: Vec::new(),
            settled: Mutex::new(Vec::new()),
        }
    }

    /// The ties carried in, without duplicates.
    pub fn carried(&self) -> &[LotTie] {
        &self.carried
    }

    /// The draws of the result `result` in the contest `scope` names.
    pub fn stream(self: &Arc<Self>, scope: impl Into<String>, result: impl Into<String>) -> Lot {
        Lot {
            book: Arc::clone(self),
            scope: scope.into(),
            result: result.into(),
            draws: Vec::new(),
        }
    }

    /// Every tie settled by lot so far, once each, in a fixed order.
    pub fn settled(&self) -> Vec<LotTie> {
        let mut ties = self
            .settled
            .lock()
            .map(|ties| ties.clone())
            .unwrap_or_else(|poisoned| poisoned.into_inner().clone());
        ties.sort_by(|a, b| {
            (
                &a.result,
                a.round,
                a.vote_count,
                a.seats,
                &a.tied_candidate_ids,
            )
                .cmp(&(
                    &b.result,
                    b.round,
                    b.vote_count,
                    b.seats,
                    &b.tied_candidate_ids,
                ))
        });
        ties
    }

    fn record_settled(&self, tie: LotTie) {
        let mut ties = match self.settled.lock() {
            Ok(ties) => ties,
            Err(poisoned) => poisoned.into_inner(),
        };
        if !ties.iter().any(|known| known.same_tie(&tie)) {
            ties.push(tie);
        }
    }
}

/// The draws of one result.
#[derive(Debug, Clone)]
pub struct Lot {
    book: Arc<LotBook>,
    scope: String,
    result: String,
    draws: Vec<LotDraw>,
}

/// The stream of one draw of [`LotAlgorithm::V1`] (see the module's
/// documentation). Its key hashes V1's own name, whatever the current
/// algorithm is.
fn tie_stream_v1(
    seed: &LotSeed,
    scope: &str,
    round: Option<u64>,
    vote_count: u64,
    sorted: &[String],
) -> ChaCha20Rng {
    let mut hasher = Sha256::new();
    hasher.update(LotAlgorithm::V1.name().as_bytes());
    hasher.update([0u8]);
    hasher.update(seed.bytes());
    hasher.update(scope.as_bytes());
    hasher.update([0u8]);
    if let Some(round) = round {
        hasher.update(round.to_string().as_bytes());
    }
    hasher.update([0u8]);
    hasher.update(vote_count.to_string().as_bytes());
    hasher.update([0u8]);
    for id in sorted {
        hasher.update(id.as_bytes());
        hasher.update([0u8]);
    }
    ChaCha20Rng::from_seed(hasher.finalize().into())
}

/// A uniformly drawn index below `n` (`n > 0`) from `rng`.
fn index_below(rng: &mut ChaCha20Rng, n: u64) -> u64 {
    // 2^64 mod n: the words above u64::MAX - rejected would favour the
    // lowest indexes.
    let rejected = (u64::MAX % n + 1) % n;
    let limit = u64::MAX - rejected;
    loop {
        let word = rng.next_u64();
        if word <= limit {
            return word % n;
        }
    }
}

/// The index `seed` draws by the current algorithm in `scope` among `sorted`
/// (not empty), each with `vote_count` votes in `round`.
fn draw_from(
    seed: &LotSeed,
    scope: &str,
    round: Option<u64>,
    vote_count: u64,
    sorted: &[String],
) -> u64 {
    LotAlgorithm::CURRENT.draw(seed, scope, round, vote_count, sorted)
}

impl Lot {
    /// Settles a tie for `seats` seats among `tied` (in any order;
    /// duplicates count once), each with `vote_count` votes, and records the
    /// draws: the candidates an earlier tally drew for the same tie, if it
    /// is carried, or else one draw per seat from the tally's seed. Returns
    /// the candidates drawn in order, one per seat (all of them when there
    /// are no more than seats).
    pub fn settle(
        &mut self,
        contest_id: &str,
        round: Option<u64>,
        vote_count: u64,
        seats: u64,
        tied: &[String],
    ) -> Vec<String> {
        let mut sorted = tied.to_vec();
        sorted.sort();
        sorted.dedup();
        let seats = seats.min(sorted.len() as u64);
        if seats == 0 {
            return Vec::new();
        }
        let mut tie = LotTie {
            scope: self.scope.clone(),
            result: self.result.clone(),
            contest_id: contest_id.to_string(),
            round,
            vote_count,
            seats,
            tied_candidate_ids: sorted.clone(),
            chosen_candidate_ids: Vec::new(),
            origin: self.book.seed.origin(),
        };
        let carried = self
            .book
            .carried
            .iter()
            .find(|known| known.same_tie(&tie))
            .cloned();
        let mut remaining = sorted;
        for seat in 0..seats {
            // A carried tie draws a candidate among those left for each seat
            // (`LotBook::new` checked it).
            let chosen_index = match carried
                .as_ref()
                .and_then(|known| known.chosen_candidate_ids.get(seat as usize))
                .and_then(|id| remaining.iter().position(|left| left == id))
            {
                Some(index) => index as u64,
                None => draw_from(&self.book.seed, &self.scope, round, vote_count, &remaining),
            };
            let chosen = remaining[chosen_index as usize].clone();
            self.draws.push(LotDraw {
                draw_index: self.draws.len() as u64,
                contest_id: contest_id.to_string(),
                round,
                vote_count,
                seats,
                seat,
                tied_candidate_ids: remaining.clone(),
                chosen_index,
                chosen_candidate_id: chosen.clone(),
                carried_from: carried.as_ref().map(|known| known.origin.clone()),
            });
            remaining.remove(chosen_index as usize);
            tie.chosen_candidate_ids.push(chosen);
        }
        if let Some(known) = carried {
            tie.origin = known.origin;
        }
        let chosen = tie.chosen_candidate_ids.clone();
        self.book.record_settled(tie);
        chosen
    }

    /// Settles a tie for one seat ([`Lot::settle`]). None when nobody is
    /// tied.
    pub fn draw(
        &mut self,
        contest_id: &str,
        round: Option<u64>,
        vote_count: u64,
        tied: &[String],
    ) -> Option<String> {
        self.settle(contest_id, round, vote_count, 1, tied)
            .into_iter()
            .next()
    }

    pub fn record(&self) -> LotRecord {
        LotRecord {
            algorithm: LOT_ALGORITHM.to_string(),
            seed: self.book.seed.to_hex(),
            scope: self.scope.clone(),
            result: self.result.clone(),
            draws: self.draws.clone(),
        }
    }
}

/// Redoes the draws of `record` and says whether they are the recorded
/// ones: each draw from the record's seed in its scope by the algorithm the
/// record names, or, for a carried draw, from its origin's seed by the
/// algorithm its origin names. Velvet checks every carried tie with it
/// before a tally ([`LotTie::check`]); an auditor can check any record. An
/// algorithm velvet does not know is an error.
pub fn replays(record: &LotRecord) -> Result<bool, String> {
    let own_algorithm = LotAlgorithm::from_name(&record.algorithm)?;
    let own = LotSeed::from_hex(&record.seed)?;
    for (number, draw) in record.draws.iter().enumerate() {
        let (algorithm, seed) = match &draw.carried_from {
            Some(origin) => (
                LotAlgorithm::from_name(&origin.algorithm)?,
                LotSeed::from_hex(&origin.seed)?,
            ),
            None => (own_algorithm, own),
        };
        let mut sorted = draw.tied_candidate_ids.clone();
        sorted.sort();
        sorted.dedup();
        if draw.draw_index != number as u64
            || sorted != draw.tied_candidate_ids
            || sorted.is_empty()
        {
            return Ok(false);
        }
        let index = algorithm.draw(&seed, &record.scope, draw.round, draw.vote_count, &sorted);
        if index != draw.chosen_index || sorted[index as usize] != draw.chosen_candidate_id {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|id| id.to_string()).collect()
    }

    const SEED: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    /// Draws pinned for the procedure: a change to it changes them. The
    /// harness redoes the same draws with its own implementation
    /// (`packages/step-robot/src/libraries/random_election/lot.rs`).
    #[test]
    fn the_procedure_draws_the_pinned_candidates() {
        let tied: Vec<String> = (0..1000).map(|i| format!("{i:04}")).collect();
        let seed = LotSeed::from_hex(SEED).unwrap();
        let mut lot = seed.stream("election__e/contest__c");
        let drawn: Vec<Option<String>> = vec![
            lot.draw("c", Some(1), 2, &tied),
            lot.draw("c", None, 0, &tied),
            lot.draw("c", Some(3), 5, &tied[..3]),
        ];
        assert_eq!(
            drawn,
            PINNED_DRAWS
                .iter()
                .map(|id| Some(id.to_string()))
                .collect::<Vec<_>>()
        );
    }

    const PINNED_DRAWS: [&str; 3] = ["0841", "0517", "0000"];

    #[test]
    fn the_same_seed_and_scope_draw_the_same_candidates() {
        let seed = LotSeed::from_hex(SEED).unwrap();
        let tied = ids(&["c", "a", "b", "d"]);
        let mut first = seed.stream("election/contest");
        let mut second = seed.stream("election/contest");
        for round in 0..20 {
            assert_eq!(
                first.draw("contest", Some(round), 3, &tied),
                second.draw("contest", Some(round), 3, &tied)
            );
        }
        assert_eq!(first.record(), second.record());
        assert!(replays(&first.record()).unwrap());
    }

    #[test]
    fn the_order_of_the_tied_candidates_does_not_matter() {
        let seed = LotSeed::from_hex(SEED).unwrap();
        let mut sorted = seed.stream("scope");
        let mut shuffled = seed.stream("scope");
        let a = sorted.draw("contest", None, 2, &ids(&["a", "b", "c"]));
        let b = shuffled.draw("contest", None, 2, &ids(&["c", "a", "b", "a"]));
        assert_eq!(a, b);
        assert_eq!(sorted.draws[0].tied_candidate_ids, ids(&["a", "b", "c"]));
    }

    #[test]
    fn scopes_and_seeds_draw_independent_streams() {
        let seed = LotSeed::from_hex(SEED).unwrap();
        let tied: Vec<String> = (0..1000).map(|i| format!("{i:04}")).collect();
        let draw = |seed: LotSeed, scope: &str, round: Option<u64>, votes: u64| {
            seed.stream(scope).draw("c", round, votes, &tied)
        };
        let base = draw(seed, "one", None, 1);
        assert_ne!(base, draw(seed, "two", None, 1));
        assert_ne!(base, draw(seed, "one", Some(1), 1));
        assert_ne!(base, draw(seed, "one", None, 2));
        let other = LotSeed::from_hex(&SEED.replace("00", "ff")).unwrap();
        assert_ne!(base, draw(other, "one", None, 1));
    }

    #[test]
    fn every_index_can_be_drawn() {
        let seed = LotSeed::from_hex(SEED).unwrap();
        let mut lot = seed.stream("spread");
        let tied = ids(&["a", "b", "c"]);
        let mut seen = std::collections::BTreeSet::new();
        for votes in 0..60 {
            seen.insert(lot.draw("c", None, votes, &tied).unwrap());
        }
        assert_eq!(seen.len(), 3);
        assert!(lot
            .draws
            .iter()
            .enumerate()
            .all(|(index, draw)| draw.draw_index == index as u64));
    }

    #[test]
    fn a_seed_reads_and_writes_as_hex() {
        let seed = LotSeed::from_hex(SEED).unwrap();
        assert_eq!(seed.to_hex(), SEED);
        assert_eq!(serde_json::to_value(seed).unwrap(), serde_json::json!(SEED));
        assert!(LotSeed::from_hex("00").is_err());
        assert!(LotSeed::from_hex("zz").is_err());
        assert_ne!(LotSeed::from_os().unwrap(), LotSeed::from_os().unwrap());
    }

    #[test]
    fn a_changed_record_does_not_replay() {
        let seed = LotSeed::from_hex(SEED).unwrap();
        let mut lot = seed.stream("scope");
        lot.draw("c", None, 4, &ids(&["a", "b", "c", "d", "e"]));
        let mut record = lot.record();
        assert!(replays(&record).unwrap());
        let chosen = record.draws[0].chosen_index;
        record.draws[0].chosen_index = (chosen + 1) % 5;
        record.draws[0].chosen_candidate_id =
            record.draws[0].tied_candidate_ids[record.draws[0].chosen_index as usize].clone();
        assert!(!replays(&record).unwrap());
    }

    /// The tie `seed` settles for `seats` seats among `tied` in the result
    /// "area", as a later tally would carry it from results "earlier".
    fn settled_tie(seed: LotSeed, seats: u64, votes: u64, tied: &[&str]) -> LotTie {
        let book = Arc::new(LotBook::fresh(seed));
        book.stream("scope", "area")
            .settle("c", None, votes, seats, &ids(tied));
        let mut tie = book.settled().remove(0);
        tie.origin.results = Some("earlier".to_string());
        tie
    }

    #[test]
    fn a_carried_tie_keeps_the_candidates_drawn_then() {
        let tied = ["a", "b", "c", "d", "e"];
        let earlier = LotSeed::from_hex(SEED).unwrap();
        let carried = settled_tie(earlier, 2, 4, &tied);
        assert_eq!(carried.chosen_candidate_ids.len(), 2);
        assert_eq!(carried.origin.seed, SEED);
        // A tally from other seeds keeps them for the same tie, and records
        // where they come from; the record replays from the origin's seed.
        for byte in 0..8u8 {
            let seed = LotSeed::from_hex(&format!("{byte:02x}").repeat(32)).unwrap();
            let book = Arc::new(LotBook::new(seed, vec![carried.clone()]).unwrap());
            let mut lot = book.stream("scope", "area");
            assert_eq!(
                lot.settle("c", None, 4, 2, &ids(&["e", "d", "c", "b", "a"])),
                carried.chosen_candidate_ids
            );
            let record = lot.record();
            assert_eq!(record.seed, seed.to_hex());
            assert!(record
                .draws
                .iter()
                .all(|draw| draw.carried_from.as_ref() == Some(&carried.origin)));
            assert_eq!(record.draws[1].seat, 1);
            assert_eq!(record.draws[1].seats, 2);
            assert!(replays(&record).unwrap());
            // What this tally settled carries the first tally's origin on.
            assert_eq!(book.settled(), vec![carried.clone()]);
        }
    }

    #[test]
    fn a_changed_tie_is_drawn_from_the_tally_s_own_seed() {
        let tied: Vec<String> = (0..1000).map(|i| format!("{i:04}")).collect();
        let tied: Vec<&str> = tied.iter().map(String::as_str).collect();
        let carried = settled_tie(LotSeed::from_hex(SEED).unwrap(), 1, 4, &tied);
        let own = LotSeed::from_hex(&"ab".repeat(32)).unwrap();
        let book = Arc::new(LotBook::new(own, vec![carried.clone()]).unwrap());
        let fresh = |result: &str, votes: u64, seats: u64, tied: &[&str]| {
            let mut lot = book.stream("scope", result);
            let chosen = lot.settle("c", None, votes, seats, &ids(tied));
            let mut alone = own.stream("scope");
            let expected = alone.settle("c", None, votes, seats, &ids(tied));
            assert_eq!(chosen, expected, "{result} {votes} {seats}");
            assert!(lot.record().draws.iter().all(|d| d.carried_from.is_none()));
            assert!(replays(&lot.record()).unwrap());
        };
        // Another result, other votes, other seats, other tied candidates.
        fresh("contest", 4, 1, &tied);
        fresh("area", 5, 1, &tied);
        fresh("area", 4, 2, &tied);
        fresh("area", 4, 1, &tied[1..]);
        let settled = book.settled();
        assert_eq!(settled.len(), 4);
        assert!(settled.iter().all(|tie| tie.origin == own.origin()));
    }

    /// Velvet replays a draw by the algorithm its record names, and keeps
    /// every algorithm it ever recorded under the name it recorded: a rerun
    /// of a tally session carries the ties of its earlier runs, by whichever
    /// algorithm drew them. A name velvet does not know is refused.
    #[test]
    fn a_draw_replays_by_the_algorithm_its_record_names() {
        assert_eq!(
            LotAlgorithm::V1.name(),
            "velvet-lot-v1:sha256-chacha20-rejection",
            "a recorded name never changes"
        );
        assert_eq!(LOT_ALGORITHM, LotAlgorithm::CURRENT.name());
        assert!(LotAlgorithm::ALL.contains(&LotAlgorithm::CURRENT));
        for algorithm in LotAlgorithm::ALL {
            assert_eq!(LotAlgorithm::from_name(algorithm.name()), Ok(algorithm));
        }
        let seed = LotSeed::from_hex(SEED).unwrap();
        let mut lot = seed.stream("scope");
        lot.draw("c", None, 2, &ids(&["a", "b", "c"]));
        let mut record = lot.record();
        assert_eq!(record.algorithm, LotAlgorithm::V1.name());
        assert!(replays(&record).unwrap());
        record.algorithm = "velvet-lot-v9:unknown".to_string();
        let unknown = replays(&record).unwrap_err();
        assert_eq!(unknown, "Unknown lot algorithm \"velvet-lot-v9:unknown\"");
        // A carried tie of an unknown algorithm is refused before the tally.
        let mut carried = settled_tie(seed, 1, 3, &["a", "b", "c"]);
        assert!(LotBook::new(seed, vec![carried.clone()]).is_ok());
        carried.origin.algorithm = "velvet-lot-v9:unknown".to_string();
        let refused = LotBook::new(seed, vec![carried]).unwrap_err();
        assert!(refused.contains("Unknown lot algorithm"), "{refused}");
    }

    #[test]
    fn a_carried_tie_must_be_its_origin_s_draw() {
        let tied = ["a", "b", "c", "d"];
        let carried = settled_tie(LotSeed::from_hex(SEED).unwrap(), 1, 3, &tied);
        let own = LotSeed::from_hex(&"cd".repeat(32)).unwrap();
        assert!(LotBook::new(own, vec![carried.clone(), carried.clone()]).is_ok());
        let mut forged = carried.clone();
        let other = tied
            .iter()
            .find(|id| **id != carried.chosen_candidate_ids[0])
            .unwrap();
        forged.chosen_candidate_ids = vec![other.to_string()];
        let refused = LotBook::new(own, vec![forged.clone()]).unwrap_err();
        assert!(refused.contains("not the ones seed"), "{refused}");
        // Two different draws of the same tie, each its own origin's.
        let many: Vec<String> = (0..1000).map(|i| format!("{i:04}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let first = settled_tie(LotSeed::from_hex(SEED).unwrap(), 1, 3, &many);
        let second = settled_tie(LotSeed::from_hex(&"ef".repeat(32)).unwrap(), 1, 3, &many);
        assert_ne!(first.chosen_candidate_ids, second.chosen_candidate_ids);
        let both = LotBook::new(own, vec![first, second]).unwrap_err();
        assert!(both.contains("Two carried ties"), "{both}");
        // Not one candidate per seat, or unsorted.
        let mut short = carried.clone();
        short.seats = 2;
        assert!(LotBook::new(own, vec![short]).is_err());
        let mut unsorted = carried.clone();
        unsorted.tied_candidate_ids.reverse();
        assert!(LotBook::new(own, vec![unsorted]).is_err());
    }
}
