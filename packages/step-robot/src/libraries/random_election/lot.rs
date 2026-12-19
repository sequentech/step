// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Redoes a lot velvet drew, from the procedure its record names
//! (`velvet-lot-v1:sha256-chacha20-rejection`,
//! `packages/velvet/src/pipes/do_tally/lot.rs`), without velvet's code: the
//! draw's key is SHA-256 over the seed, the scope and the tie; the stream is
//! ChaCha20 under that key with nonce and counter starting at zero, read as
//! little-endian 64-bit words; a word above `u64::MAX - (2^64 mod n)` is
//! skipped and the next one taken modulo `n` picks the index among the tied
//! candidates sorted by id.

use serde_json::Value as Json;
use sha2::{Digest, Sha256};

/// The procedure this module redoes.
pub const ALGORITHM: &str = "velvet-lot-v1:sha256-chacha20-rejection";

/// The seed every lot of a core-lane count of the election of `seed` is drawn
/// from: the seed in 64 hexadecimal digits. Velvet gets it as the do-tally
/// pipe's `lot_seed`, so the same election draws the same lots every run.
pub fn seed_for(election_seed: u64) -> String {
    format!("{election_seed:064x}")
}

fn quarter(state: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    state[a] = state[a].wrapping_add(state[b]);
    state[d] = (state[d] ^ state[a]).rotate_left(16);
    state[c] = state[c].wrapping_add(state[d]);
    state[b] = (state[b] ^ state[c]).rotate_left(12);
    state[a] = state[a].wrapping_add(state[b]);
    state[d] = (state[d] ^ state[a]).rotate_left(8);
    state[c] = state[c].wrapping_add(state[d]);
    state[b] = (state[b] ^ state[c]).rotate_left(7);
}

/// The ChaCha20 block of `key` at `counter` (words 12 and 13) and `nonce`
/// (words 14 and 15).
fn block(key: &[u8; 32], counter: u64, nonce: [u32; 2]) -> [u32; 16] {
    let mut input = [0u32; 16];
    input[..4].copy_from_slice(&[0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574]);
    for (word, bytes) in input[4..12].iter_mut().zip(key.chunks_exact(4)) {
        *word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    }
    input[12] = counter as u32;
    input[13] = (counter >> 32) as u32;
    input[14] = nonce[0];
    input[15] = nonce[1];
    let mut state = input;
    for _ in 0..10 {
        quarter(&mut state, 0, 4, 8, 12);
        quarter(&mut state, 1, 5, 9, 13);
        quarter(&mut state, 2, 6, 10, 14);
        quarter(&mut state, 3, 7, 11, 15);
        quarter(&mut state, 0, 5, 10, 15);
        quarter(&mut state, 1, 6, 11, 12);
        quarter(&mut state, 2, 7, 8, 13);
        quarter(&mut state, 3, 4, 9, 14);
    }
    for (out, original) in state.iter_mut().zip(input) {
        *out = out.wrapping_add(original);
    }
    state
}

/// The 64-bit words of the ChaCha20 stream of `key`.
fn words(key: [u8; 32]) -> impl Iterator<Item = u64> {
    (0u64..).flat_map(move |counter| {
        let block = block(&key, counter, [0, 0]);
        (0..8).map(move |pair| u64::from(block[2 * pair]) | (u64::from(block[2 * pair + 1]) << 32))
    })
}

/// The index the lot of `seed` (64 hexadecimal digits) draws in `scope` for
/// a tie in `round` of `tied` (sorted by id) with `votes` each.
///
/// # Errors
/// When the seed is not 32 bytes in hexadecimal, or nobody is tied.
pub fn index(
    seed: &str,
    scope: &str,
    round: Option<u64>,
    votes: u64,
    tied: &[String],
) -> Result<usize, String> {
    let seed = hex::decode(seed).map_err(|error| format!("lot seed {seed:?}: {error}"))?;
    if seed.len() != 32 {
        return Err(format!("lot seed of {} bytes, not 32", seed.len()));
    }
    if tied.is_empty() {
        return Err("a lot among nobody".to_string());
    }
    let mut hasher = Sha256::new();
    hasher.update(ALGORITHM.as_bytes());
    hasher.update([0u8]);
    hasher.update(&seed);
    hasher.update(scope.as_bytes());
    hasher.update([0u8]);
    if let Some(round) = round {
        hasher.update(round.to_string().as_bytes());
    }
    hasher.update([0u8]);
    hasher.update(votes.to_string().as_bytes());
    hasher.update([0u8]);
    for id in tied {
        hasher.update(id.as_bytes());
        hasher.update([0u8]);
    }
    let key: [u8; 32] = hasher.finalize().into();
    let n = tied.len() as u64;
    let limit = u64::MAX - (u64::MAX % n + 1) % n;
    words(key)
        .find(|word| *word <= limit)
        .map(|word| (word % n) as usize)
        .ok_or_else(|| "the stream ended".to_string())
}

fn text(value: &Json) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn ids(value: &Json) -> Vec<String> {
    value.as_array().into_iter().flatten().map(text).collect()
}

/// The lot scope of a contest: its folder in the do-tally output.
pub fn scope_of(election_id: &str, contest_id: &str) -> String {
    format!("election__{election_id}/contest__{contest_id}")
}

/// One recorded draw, with the candidates by name, to compare with the
/// reference's tie ([`super::check`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draw {
    /// The instant-runoff round; none for a tie for the last seats.
    pub round: Option<u64>,
    /// The votes of each tied candidate.
    pub votes: u64,
    /// The seats the tie shares, and the one this draw fills (from 0).
    pub seats: u64,
    pub seat: u64,
    /// The candidates the draw is among (those the earlier draws of the tie
    /// left), sorted by name.
    pub tied: Vec<String>,
    /// The candidate drawn.
    pub chosen: String,
    /// For a draw carried from an earlier tally: the seed that drew it and
    /// the results that did.
    pub carried: Option<(String, Option<String>)>,
}

/// The draws of the lot record `record` (`LotRecord`), each candidate named
/// as `names` says.
pub fn draws_of(record: &Json, names: &dyn Fn(&str) -> String) -> Vec<Draw> {
    record["draws"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|draw| {
            let mut tied: Vec<String> = ids(&draw["tied_candidate_ids"])
                .iter()
                .map(|id| names(id))
                .collect();
            tied.sort();
            let origin = &draw["carried_from"];
            Draw {
                round: draw["round"].as_u64(),
                votes: draw["vote_count"].as_u64().unwrap_or(0),
                seats: draw["seats"].as_u64().unwrap_or(0),
                seat: draw["seat"].as_u64().unwrap_or(0),
                tied,
                chosen: names(&text(&draw["chosen_candidate_id"])),
                carried: (!origin.is_null()).then(|| {
                    (
                        text(&origin["seed"]),
                        origin["results"].as_str().map(str::to_string),
                    )
                }),
            }
        })
        .collect()
}

/// Where an earlier run of the tally session drew its lots: its seed and its
/// results event.
pub type Origin = (String, String);

/// What velvet must have given a count's lots.
#[derive(Clone, Copy, Debug, Default)]
pub struct Expected<'a> {
    /// The seed the caller gave velvet; none when velvet drew its own.
    pub seed: Option<&'a str>,
    /// The contest's lot scope ([`scope_of`]).
    pub scope: Option<&'a str>,
    /// The earlier runs a draw may be carried from: none for a count that is
    /// no rerun (the core lane, a tally session's first run). A draw carried
    /// from anywhere else fails, even one its own seed would make: the record
    /// under test names that seed, so redoing the draw from it alone would
    /// let any draw pass as carried.
    pub carried_from: &'a [Origin],
}

/// What is wrong with the lot record `record` (`LotRecord`): drawn by
/// another procedure, from another seed or in another scope than `expected`
/// says, carried from a run `expected` does not name, or a draw this module
/// does not redo: each draw from the record's seed and scope, a carried
/// draw from the seed it was carried from.
pub fn check_record(record: &Json, at: &str, expected: Expected<'_>) -> Vec<String> {
    let mut found = Vec::new();
    if record["algorithm"] != ALGORITHM {
        found.push(format!(
            "{at}: lot drawn by {}, not {ALGORITHM}",
            record["algorithm"]
        ));
        return found;
    }
    let recorded = text(&record["seed"]);
    if let Some(seed) = expected.seed {
        if recorded != seed {
            found.push(format!(
                "{at}: lot seed {recorded}, but velvet was given {seed}"
            ));
        }
    }
    let scope = text(&record["scope"]);
    if let Some(wanted) = expected.scope {
        if scope != wanted {
            found.push(format!(
                "{at}: lot drawn in scope {scope:?}, not the contest's {wanted:?}"
            ));
        }
    }
    let mut seat = 0;
    for (number, draw) in record["draws"].as_array().into_iter().flatten().enumerate() {
        let tied = ids(&draw["tied_candidate_ids"]);
        let mut sorted = tied.clone();
        sorted.sort();
        sorted.dedup();
        if draw["draw_index"].as_u64() != Some(number as u64) || sorted != tied {
            found.push(format!(
                "{at}: lot draw {number} is out of order or its tie unsorted: {draw}"
            ));
            continue;
        }
        // The draws of a tie for several seats follow each other, seat 0 first.
        if draw["seat"].as_u64() != Some(seat) {
            found.push(format!(
                "{at}: lot draw {number} fills seat {} where seat {seat} comes next",
                draw["seat"]
            ));
        }
        let seats = draw["seats"].as_u64().unwrap_or(0);
        seat = if seat + 1 < seats { seat + 1 } else { 0 };
        let origin = &draw["carried_from"];
        let from = if origin.is_null() {
            recorded.clone()
        } else {
            if origin["algorithm"] != ALGORITHM {
                found.push(format!(
                    "{at}: lot draw {number} was carried from a draw by {}",
                    origin["algorithm"]
                ));
                continue;
            }
            let named = (text(&origin["seed"]), text(&origin["results"]));
            if !expected.carried_from.contains(&named) {
                found.push(format!(
                    "{at}: lot draw {number} is carried from seed {} of results {:?}, \
                     which no earlier run of the tally session drew from (expected {:?})",
                    named.0, named.1, expected.carried_from
                ));
                continue;
            }
            named.0
        };
        let round = draw["round"].as_u64();
        let votes = draw["vote_count"].as_u64().unwrap_or(0);
        match index(&from, &scope, round, votes, &tied) {
            Ok(expected) => {
                let chosen = text(&draw["chosen_candidate_id"]);
                if draw["chosen_index"].as_u64() != Some(expected as u64)
                    || tied.get(expected) != Some(&chosen)
                {
                    found.push(format!(
                        "{at}: lot draw {number} chose {chosen:?}, seed {from} draws {:?} among {tied:?}",
                        tied.get(expected)
                    ));
                }
            }
            Err(error) => found.push(format!("{at}: lot draw {number}: {error}")),
        }
    }
    if seat != 0 {
        found.push(format!(
            "{at}: the lot's last tie has fewer draws than seats"
        ));
    }
    found
}

/// The seeds the lot records of a contest result (`ContestResult`, or the
/// annotations windmill stores with it) name: the tally's, and those its
/// carried draws came from with the results that drew them.
pub fn seeds_of(result: &Json) -> (Vec<String>, Vec<(String, Option<String>)>) {
    let mut own = Vec::new();
    let mut carried = Vec::new();
    for lot in [
        &result["process_results"]["lot"],
        &result["tie_break"]["lot"],
    ] {
        if lot.is_null() {
            continue;
        }
        own.push(text(&lot["seed"]));
        for draw in lot["draws"].as_array().into_iter().flatten() {
            let origin = &draw["carried_from"];
            if !origin.is_null() {
                carried.push((
                    text(&origin["seed"]),
                    origin["results"].as_str().map(str::to_string),
                ));
            }
        }
    }
    (own, carried)
}

/// What is wrong with the lots of a contest result (`ContestResult`, or the
/// annotations windmill stores with it): each record as [`check_record`]
/// says, and each decision taken by lot must be a recorded draw: an
/// instant-runoff round's `Random` resolution (`process_results`) and a tie
/// for the last seats (`tie_break`), whose drawn candidates are the ones it
/// elects. Whether each draw is a draw of the reference's tie is
/// [`super::check`]'s.
pub fn check_result(result: &Json, at: &str, expected: Expected<'_>) -> Vec<String> {
    let mut found = Vec::new();
    let runoff = &result["process_results"];
    if !runoff["lot"].is_null() {
        found.extend(check_record(&runoff["lot"], at, expected));
    }
    let draws = runoff["lot"]["draws"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for resolution in runoff["tie_resolutions"].as_array().into_iter().flatten() {
        if resolution["method_used"] != "Random" {
            continue;
        }
        let recorded = draws.iter().any(|draw| {
            draw["round"] == resolution["round_number"]
                && draw["chosen_candidate_id"] == resolution["resolved_by_candidate_id"]
                && draw["tied_candidate_ids"] == resolution["tied_candidate_ids"]
        });
        if !recorded {
            found.push(format!(
                "{at}: the tie settled by lot {resolution} is not a recorded draw"
            ));
        }
    }
    let seats = &result["tie_break"];
    if seats.is_null() {
        return found;
    }
    let lot = &seats["lot"];
    if seats["tie_breaking_policy"] == "random" {
        if lot.is_null() {
            found.push(format!(
                "{at}: a tie for the last seats settled by lot without a record"
            ));
            return found;
        }
        found.extend(check_record(lot, at, expected));
        let drawn: Vec<String> = lot["draws"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|draw| text(&draw["chosen_candidate_id"]))
            .collect();
        if drawn != ids(&seats["elected_candidate_ids"]) {
            found.push(format!(
                "{at}: the lot drew {drawn:?} for the last seats, {} are elected",
                seats["elected_candidate_ids"]
            ));
        }
    } else if !lot.is_null() {
        found.push(format!(
            "{at}: a lot drawn for a tie left to an external procedure"
        ));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8439, 2.3.2: the block function's test vector. Its 96-bit nonce
    /// and 32-bit counter are words 12 to 15 as here.
    #[test]
    fn the_block_function_matches_rfc_8439() {
        let key: Vec<u8> = (0u8..32).collect();
        let key: [u8; 32] = key.try_into().unwrap();
        // Counter 1 in word 12, nonce 00000009 0000004a 00000000 in words 13-15.
        let counter = 1u64 | (0x0900_0000u64 << 32);
        let out = block(&key, counter, [0x4a00_0000, 0]);
        let expected: [u32; 16] = [
            0xe4e7_f110,
            0x1559_3bd1,
            0x1fdd_0f50,
            0xc471_20a3,
            0xc7f4_d1c7,
            0x0368_c033,
            0x9aaa_2204,
            0x4e6c_d4c3,
            0x4664_82d2,
            0x09aa_9f07,
            0x05d7_c214,
            0xa202_8bd9,
            0xd19c_12b5,
            0xb94e_16de,
            0xe883_d0cb,
            0x4e3c_50a2,
        ];
        assert_eq!(out, expected);
    }

    /// The draws velvet's own implementation pins
    /// (`the_procedure_draws_the_pinned_candidates`,
    /// `packages/velvet/src/pipes/do_tally/lot.rs`).
    #[test]
    fn the_draws_are_the_ones_velvet_pins() {
        let seed = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        let tied: Vec<String> = (0..1000).map(|i| format!("{i:04}")).collect();
        let scope = "election__e/contest__c";
        let drawn = [
            index(seed, scope, Some(1), 2, &tied).unwrap(),
            index(seed, scope, None, 0, &tied).unwrap(),
            index(seed, scope, Some(3), 5, &tied[..3]).unwrap(),
        ];
        assert_eq!(drawn, [841, 517, 0]);
    }

    #[test]
    fn a_draw_is_a_function_of_the_seed_the_scope_and_the_tie() {
        let tied: Vec<String> = (0..1000).map(|i| format!("{i:04}")).collect();
        let seed = seed_for(161);
        let base = index(&seed, "s", Some(1), 2, &tied).unwrap();
        assert_eq!(base, index(&seed, "s", Some(1), 2, &tied).unwrap());
        assert_ne!(base, index(&seed, "t", Some(1), 2, &tied).unwrap());
        assert_ne!(base, index(&seed, "s", None, 2, &tied).unwrap());
        assert_ne!(base, index(&seed_for(162), "s", Some(1), 2, &tied).unwrap());
        assert!(index("00", "s", None, 0, &tied).is_err());
        assert!(index(&seed, "s", None, 0, &[]).is_err());
    }

    #[test]
    fn the_election_seed_gives_a_32_byte_lot_seed() {
        assert_eq!(seed_for(1).len(), 64);
        assert!(seed_for(u64::MAX).ends_with("ffffffffffffffff"));
    }

    fn seat_result(seed: &str, chosen: &str) -> Json {
        let tied = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let index = index(seed, "s", None, 4, &tied).unwrap();
        serde_json::json!({"tie_break": {
            "tie_breaking_policy": "random",
            "elected_candidate_ids": [chosen],
            "lot": {"algorithm": ALGORITHM, "seed": seed, "scope": "s", "draws": [{
                "draw_index": 0, "round": null, "vote_count": 4, "seats": 1, "seat": 0,
                "tied_candidate_ids": tied, "chosen_index": index, "chosen_candidate_id": chosen,
            }]},
        }})
    }

    fn given(seed: &str) -> Expected<'_> {
        Expected {
            seed: Some(seed),
            scope: Some("s"),
            carried_from: &[],
        }
    }

    #[test]
    fn a_recorded_lot_must_be_the_seed_s_draw() {
        let seed = seed_for(7);
        let tied = ["a", "b", "c"];
        let chosen = tied[index(&seed, "s", None, 4, &tied.map(String::from)).unwrap()];
        assert!(check_result(&seat_result(&seed, chosen), "x", given(&seed)).is_empty());
        // Given another seed than the one recorded.
        assert_eq!(
            check_result(&seat_result(&seed, chosen), "x", given(&seed_for(8))).len(),
            1
        );
        // Another candidate than the seed draws.
        let other = tied.iter().find(|id| **id != chosen).unwrap();
        assert!(!check_result(&seat_result(&seed, other), "x", Expected::default()).is_empty());
        // A tied candidate elected without a draw.
        let mut result = seat_result(&seed, chosen);
        result["tie_break"]["elected_candidate_ids"] = serde_json::json!([chosen, "d"]);
        assert_eq!(check_result(&result, "x", Expected::default()).len(), 1);
        let mut result = seat_result(&seed, chosen);
        result["tie_break"]["lot"] = Json::Null;
        assert_eq!(check_result(&result, "x", Expected::default()).len(), 1);
        // A full runoff tie settled by lot must be a recorded draw.
        let runoff = serde_json::json!({"process_results": {
            "tie_resolutions": [{"round_number": 2, "method_used": "Random",
                "tied_candidate_ids": ["a", "b"], "resolved_by_candidate_id": "a"}],
            "lot": {"algorithm": ALGORITHM, "seed": seed, "scope": "s", "draws": []},
        }});
        assert_eq!(check_result(&runoff, "x", Expected::default()).len(), 1);
    }

    #[test]
    fn a_lot_drawn_in_another_scope_or_carried_from_another_seed_is_reported() {
        let seed = seed_for(7);
        let tied = ["a", "b", "c"];
        let chosen = tied[index(&seed, "s", None, 4, &tied.map(String::from)).unwrap()];
        let result = seat_result(&seed, chosen);
        let other_scope = Expected {
            seed: Some(&seed),
            scope: Some("t"),
            carried_from: &[],
        };
        let found = check_result(&result, "x", other_scope);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("scope"), "{found:?}");
        // A draw carried from an earlier seed is redone from that seed, not
        // the record's own.
        let mut carried = seat_result(&seed_for(9), chosen);
        carried["tie_break"]["lot"]["draws"][0]["carried_from"] =
            serde_json::json!({"algorithm": ALGORITHM, "seed": seed, "results": "r1"});
        let first_run = [(seed.clone(), "r1".to_string())];
        let own = seed_for(9);
        let rerun = Expected {
            carried_from: &first_run,
            ..given(&own)
        };
        assert!(check_result(&carried, "x", rerun).is_empty());
        // A seed whose draw is another candidate.
        let other = (10..)
            .map(seed_for)
            .find(|other| {
                index(other, "s", None, 4, &tied.map(String::from))
                    != index(&seed, "s", None, 4, &tied.map(String::from))
            })
            .unwrap();
        carried["tie_break"]["lot"]["draws"][0]["carried_from"]["seed"] = serde_json::json!(other);
        assert_eq!(check_result(&carried, "x", rerun).len(), 1);
        let (own, from) = seeds_of(&carried);
        assert_eq!(own, vec![seed_for(9)]);
        assert_eq!(from, vec![(other, Some("r1".to_string()))]);
    }

    /// A forged draw labelled as carried names a seed that makes it: the
    /// check redoes the draw from that seed, so it passes only if the seed
    /// and results are an earlier run's the test knows of.
    #[test]
    fn a_draw_carried_from_no_earlier_run_is_reported() {
        let tied = ["a", "b", "c"].map(String::from);
        let own = seed_for(9);
        // The candidate the forger wants, and a seed whose draw it is.
        let wanted = &tied[(index(&own, "s", None, 4, &tied).unwrap() + 1) % 3];
        let forged_seed = (10..)
            .map(seed_for)
            .find(|seed| tied[index(seed, "s", None, 4, &tied).unwrap()] == *wanted)
            .unwrap();
        let mut forged = seat_result(&own, wanted);
        forged["tie_break"]["lot"]["draws"][0]["chosen_index"] =
            serde_json::json!(tied.iter().position(|id| id == wanted));
        forged["tie_break"]["lot"]["draws"][0]["carried_from"] =
            serde_json::json!({"algorithm": ALGORITHM, "seed": forged_seed, "results": "r0"});
        // A first run, or the core lane: no draw may be carried.
        let found = check_result(&forged, "x", given(&own));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("no earlier run"), "{found:?}");
        // A rerun of a first run that drew from another seed or results.
        let first_run = [(seed_for(8), "r1".to_string())];
        let rerun = Expected {
            carried_from: &first_run,
            ..given(&own)
        };
        assert_eq!(check_result(&forged, "x", rerun).len(), 1);
        let same_seed = [(forged_seed.clone(), "r1".to_string())];
        let rerun = Expected {
            carried_from: &same_seed,
            ..given(&own)
        };
        assert_eq!(check_result(&forged, "x", rerun).len(), 1);
        // The run it names.
        let named = [(forged_seed.clone(), "r0".to_string())];
        let rerun = Expected {
            carried_from: &named,
            ..given(&own)
        };
        assert!(check_result(&forged, "x", rerun).is_empty());
    }

    #[test]
    fn the_draws_of_a_tie_for_several_seats_follow_each_other() {
        let seed = seed_for(3);
        let all: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let first = index(&seed, "s", None, 2, &all).unwrap();
        let left: Vec<String> = all
            .iter()
            .filter(|id| **id != all[first])
            .cloned()
            .collect();
        let second = index(&seed, "s", None, 2, &left).unwrap();
        let draw = |number: usize, seat: u64, tied: &[String], chosen: usize| {
            serde_json::json!({"draw_index": number, "round": null, "vote_count": 2, "seats": 2,
                "seat": seat, "tied_candidate_ids": tied, "chosen_index": chosen,
                "chosen_candidate_id": tied[chosen]})
        };
        let record = serde_json::json!({"algorithm": ALGORITHM, "seed": seed, "scope": "s",
            "draws": [draw(0, 0, &all, first), draw(1, 1, &left, second)]});
        assert!(check_record(&record, "x", given(&seed)).is_empty());
        let names = |id: &str| id.to_uppercase();
        let draws = draws_of(&record, &names);
        assert_eq!(draws.len(), 2);
        assert_eq!(draws[0].tied, vec!["A", "B", "C"]);
        assert_eq!(draws[1].seat, 1);
        assert_eq!(draws[1].chosen, left[second].to_uppercase());
        // One draw for a tie of two seats.
        let short = serde_json::json!({"algorithm": ALGORITHM, "seed": seed, "scope": "s",
            "draws": [draw(0, 0, &all, first)]});
        assert_eq!(check_record(&short, "x", given(&seed)).len(), 1);
    }
}
