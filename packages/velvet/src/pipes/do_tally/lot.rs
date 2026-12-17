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
//! same candidate wherever it appears (a one-area contest and its area).
//! Every draw is recorded with the result ([`LotRecord`]): the seed, the scope
//! and, for each draw, the contest, the round, the votes, the tied candidates
//! in that order, the index drawn and the candidate at that index.
//!
//! The algorithm, [`LOT_ALGORITHM`], is fully specified so an auditor can redo
//! a draw without velvet:
//! - the draw's key is SHA-256 of: the algorithm name, a zero byte, the 32
//!   seed bytes, the scope, a zero byte, the round in decimal (empty for none),
//!   a zero byte, the votes in decimal, a zero byte, and each tied candidate's
//!   id followed by a zero byte (text in UTF-8);
//! - the stream is ChaCha20 with that key, nonce zero (`rand_chacha`'s
//!   `ChaCha20Rng::from_seed`), read as little-endian 64-bit words;
//! - among `n` tied candidates the draw takes the stream's words `w` in turn,
//!   skips those above `u64::MAX - (2^64 mod n)` (so every index is equally
//!   likely), and picks index `w mod n` of the candidates sorted by id.

use rand::TryRngCore;
use rand_chacha::rand_core::{RngCore, SeedableRng};
use rand_chacha::ChaCha20Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

/// The name and version of the draw procedure, recorded with every draw.
pub const LOT_ALGORITHM: &str = "velvet-lot-v1:sha256-chacha20-rejection";
/// Seed length in bytes.
pub const LOT_SEED_BYTES: usize = 32;
/// The file in the do-tally output that records the tally's seed.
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

    /// The draws of a result of the contest `scope` names.
    pub fn stream(&self, scope: impl Into<String>) -> Lot {
        Lot::new(*self, scope)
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
    /// The tied candidates, sorted by id: the list the index points into.
    pub tied_candidate_ids: Vec<String>,
    pub chosen_index: u64,
    pub chosen_candidate_id: String,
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
    #[serde(default)]
    pub draws: Vec<LotDraw>,
}

/// What the do-tally pipe records about the tally's seed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LotSeedRecord {
    pub algorithm: String,
    pub seed: LotSeed,
    /// `config` when the tally's input gave the seed, `os` when velvet drew it.
    pub source: String,
}

/// The draws of one result.
#[derive(Debug, Clone)]
pub struct Lot {
    seed: LotSeed,
    scope: String,
    draws: Vec<LotDraw>,
}

/// The stream of one draw (see the module's documentation).
fn tie_stream(
    seed: &LotSeed,
    scope: &str,
    round: Option<u64>,
    vote_count: u64,
    sorted: &[String],
) -> ChaCha20Rng {
    let mut hasher = Sha256::new();
    hasher.update(LOT_ALGORITHM.as_bytes());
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

impl Lot {
    pub fn new(seed: LotSeed, scope: impl Into<String>) -> Self {
        Self {
            seed,
            scope: scope.into(),
            draws: Vec::new(),
        }
    }

    /// Draws one of `tied` (in any order; duplicates count once), each with
    /// `vote_count` votes, and records the draw. None when nobody is tied.
    pub fn draw(
        &mut self,
        contest_id: &str,
        round: Option<u64>,
        vote_count: u64,
        tied: &[String],
    ) -> Option<String> {
        let mut sorted = tied.to_vec();
        sorted.sort();
        sorted.dedup();
        if sorted.is_empty() {
            return None;
        }
        let mut rng = tie_stream(&self.seed, &self.scope, round, vote_count, &sorted);
        let chosen_index = index_below(&mut rng, sorted.len() as u64);
        let chosen = sorted[chosen_index as usize].clone();
        self.draws.push(LotDraw {
            draw_index: self.draws.len() as u64,
            contest_id: contest_id.to_string(),
            round,
            vote_count,
            tied_candidate_ids: sorted,
            chosen_index,
            chosen_candidate_id: chosen.clone(),
        });
        Some(chosen)
    }

    // Read by `replays`, which the velvet binary does not call.
    #[allow(dead_code)]
    pub fn draws(&self) -> &[LotDraw] {
        &self.draws
    }

    pub fn record(&self) -> LotRecord {
        LotRecord {
            algorithm: LOT_ALGORITHM.to_string(),
            seed: self.seed.to_hex(),
            scope: self.scope.clone(),
            draws: self.draws.clone(),
        }
    }
}

/// Redoes the draws of `record` from its seed and scope and says whether they
/// are the recorded ones. For auditors and tests; the velvet binary does not
/// call it.
#[allow(dead_code)]
pub fn replays(record: &LotRecord) -> Result<bool, String> {
    if record.algorithm != LOT_ALGORITHM {
        return Err(format!("Unknown lot algorithm {:?}", record.algorithm));
    }
    let mut lot = LotSeed::from_hex(&record.seed)?.stream(record.scope.clone());
    for draw in &record.draws {
        lot.draw(
            &draw.contest_id,
            draw.round,
            draw.vote_count,
            &draw.tied_candidate_ids,
        );
    }
    Ok(lot.draws() == record.draws.as_slice())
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
        assert_eq!(sorted.draws()[0].tied_candidate_ids, ids(&["a", "b", "c"]));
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
            .draws()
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
}
