// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Historical test-fixture compatibility, never a source of cryptographic randomness.
//! Reproduce CPython Random(nonnegative_int), including rejection sampling, for
//! the five area choices and the four Town Hall backgrounds. Each starts afresh.
use crate::seed::Seed;

const N: usize = 624;
struct Sampler {
    words: [u32; N],
    cursor: usize,
}
impl Sampler {
    fn from_seed(seed: &Seed) -> Self {
        // Convert the normalized decimal seed into least-significant word first.
        let mut key = vec![0u32];
        for digit in seed.digits.bytes() {
            let mut carry = u64::from(digit - b'0');
            for word in &mut key {
                let next = u64::from(*word) * 10 + carry;
                *word = next as u32;
                carry = next >> 32;
            }
            if carry != 0 {
                key.push(carry as u32);
            }
        }
        let mut words = [0u32; N];
        words[0] = 19650218;
        let mix = |x: u32, k: u32| (x ^ (x >> 30)).wrapping_mul(k);
        for i in 1..N {
            words[i] = mix(words[i - 1], 1812433253).wrapping_add(i as u32);
        }
        let mut i = 1;
        for round in 0..(N.max(key.len()) + N - 1) {
            words[i] = if round < N.max(key.len()) {
                let j = round % key.len();
                (words[i] ^ mix(words[i - 1], 1664525))
                    .wrapping_add(key[j])
                    .wrapping_add(j as u32)
            } else {
                (words[i] ^ mix(words[i - 1], 1566083941)).wrapping_sub(i as u32)
            };
            i += 1;
            if i == N {
                words[0] = words[N - 1];
                i = 1;
            }
        }
        words[0] = 1 << 31;
        Self { words, cursor: 0 }
    }
    fn next(&mut self) -> u32 {
        let i = self.cursor;
        self.cursor = (i + 1) % N;
        let x = (self.words[i] & 0x8000_0000) | (self.words[self.cursor] & 0x7fff_ffff);
        let mut y = self.words[(i + 397) % N] ^ (x >> 1) ^ if x & 1 == 1 { 0x9908_b0df } else { 0 };
        self.words[i] = y;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }
    fn below(&mut self, limit: u32) -> usize {
        loop {
            let draw = self.next() >> limit.leading_zeros();
            if draw < limit {
                return draw as usize;
            }
        }
    }
}

/// Choice masks use the same bit order as the four display settings in BallotAudit.
pub fn backgrounds(seed: &Seed) -> ([u8; 4], [usize; 5]) {
    // product of four binary levels, excluding the reference (1000).
    let mut pool: Vec<_> = (0..16).filter(|x| *x != 8).collect();
    let mut sample = Sampler::from_seed(seed);
    let ballots = std::array::from_fn(|_| pool.swap_remove(sample.below(pool.len() as u32)));
    let mut chooser = Sampler::from_seed(seed);
    let areas = std::array::from_fn(|_| chooser.below(2));
    (ballots, areas)
}

#[test]
fn original_robot_choices() {
    // Captured independently from BallotBackgrounds.backgrounds and tally_background.background.
    for (digits, ballots, areas) in [
        ("0", [14, 6, 13, 15], [1, 1, 0, 1, 1]),
        ("1", [2, 10, 13, 1], [0, 0, 1, 0, 1]),
        ("2", [14, 15, 0, 1], [0, 0, 0, 1, 0]),
        ("4711", [2, 14, 7, 12], [0, 1, 0, 1, 1]),
        ("24751", [11, 0, 12, 10], [0, 1, 0, 1, 1]),
        ("49054883451", [4, 15, 0, 1], [1, 1, 0, 0, 0]),
        (
            "79228162514264337593543950337",
            [1, 6, 4, 15],
            [0, 1, 1, 0, 0],
        ),
    ] {
        let chosen = backgrounds(&Seed {
            digits: digits.to_string(),
            source: "flag",
        });
        assert_eq!(chosen.0, ballots, "seed {digits}");
        assert_eq!(chosen.1, areas, "seed {digits}");
    }
}

impl Seed {
    pub fn record(&self, path: &std::path::Path) -> anyhow::Result<()> {
        // Only normalized decimal digits can be substituted into the replay commands.
        let seed = &self.digits;
        let replay = serde_json::json!({
            "core": format!("scripts/e2e/run.sh --suite robot --lanes core --paths ballot --seed {seed} --include family:ballot-background"),
            "stack": format!("scripts/e2e/run.sh --suite robot --lanes stack --paths tally --seed {seed} --test \"A seeded background of five area settings leaves the mayoral tally unchanged\"")
        });
        let mut out = tempfile::NamedTempFile::new_in(path)?;
        use std::io::Write;
        writeln!(
            out,
            "{{\"seed\":{seed},\"source\":\"{}\",\"replay\":{replay}}}",
            self.source
        )?;
        out.persist(path.join("background-seed.json"))?;
        Ok(())
    }
}
