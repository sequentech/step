// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! CPython's `random.Random(seed)` for an integer seed, enough of it
//! to reproduce `randbelow` and `sample`, so a seed picks the same cases it
//! picked when the libraries were Python. Never a source of real randomness.
//!
//! The same generator is in `packages/e2e/examples/background/sampling.rs`.

const N: usize = 624;

/// The Mersenne Twister state CPython seeds from an integer.
pub struct PythonRandom {
    words: [u32; N],
    cursor: usize,
}

/// Python's `int(text)` in base 10, as a normalised decimal (`"007"` reads
/// `"7"`, `" -0 "` reads `"0"`), or `None` where Python raises `ValueError`.
pub fn int_text(text: &str) -> Option<String> {
    let text = text.trim();
    let (negative, body) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    // Digits, with single underscores only between them.
    if body.is_empty()
        || body.starts_with('_')
        || body.ends_with('_')
        || body.contains("__")
        || !body.bytes().all(|b| b.is_ascii_digit() || b == b'_')
    {
        return None;
    }
    let digits: String = body.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_start_matches('0');
    Some(match (digits.is_empty(), negative) {
        (true, _) => "0".to_string(),
        (false, true) => format!("-{digits}"),
        (false, false) => digits.to_string(),
    })
}

impl PythonRandom {
    /// Seeds from a decimal integer of any size, as `random.seed(n)` does for
    /// an int: by its absolute value, so `-3` seeds as `3`.
    ///
    /// # Errors
    /// When `digits` is not a decimal integer as Python's `int()` reads it.
    pub fn from_decimal(digits: &str) -> Result<Self, String> {
        let Some(normalised) = int_text(digits) else {
            return Err(format!(
                "invalid literal for int() with base 10: {}",
                super::py::repr_str(digits)
            ));
        };
        let digits = normalised.trim_start_matches('-');
        // The seed as 32-bit words, least significant first.
        let mut key = vec![0u32];
        for digit in digits.bytes() {
            let mut carry = u64::from(digit - b'0');
            for word in &mut key {
                let next = u64::from(*word) * 10 + carry;
                *word = (next & 0xffff_ffff) as u32;
                carry = next >> 32;
            }
            if carry != 0 {
                key.push(carry as u32);
            }
        }
        while key.len() > 1 && key.last() == Some(&0) {
            key.pop();
        }
        let mut words = [0u32; N];
        words[0] = 19_650_218;
        let mix = |x: u32, k: u32| (x ^ (x >> 30)).wrapping_mul(k);
        for i in 1..N {
            words[i] = mix(words[i - 1], 1_812_433_253).wrapping_add(i as u32);
        }
        let mut i = 1;
        for round in 0..(N.max(key.len()) + N - 1) {
            words[i] = if round < N.max(key.len()) {
                let j = round % key.len();
                (words[i] ^ mix(words[i - 1], 1_664_525))
                    .wrapping_add(key[j])
                    .wrapping_add(j as u32)
            } else {
                (words[i] ^ mix(words[i - 1], 1_566_083_941)).wrapping_sub(i as u32)
            };
            i += 1;
            if i == N {
                words[0] = words[N - 1];
                i = 1;
            }
        }
        words[0] = 1 << 31;
        Ok(Self { words, cursor: 0 })
    }

    fn next_u32(&mut self) -> u32 {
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

    /// `_randbelow(limit)` for a limit below 2^32.
    pub fn below(&mut self, limit: u32) -> usize {
        assert!(limit > 0, "randbelow of zero");
        loop {
            let draw = self.next_u32() >> limit.leading_zeros();
            if draw < limit {
                return draw as usize;
            }
        }
    }

    /// `sample(population, k)` for the small populations the battery uses
    /// (CPython's list-based branch, taken when the population is at most 21 + …).
    pub fn sample<T: Clone>(&mut self, population: &[T], k: usize) -> Vec<T> {
        assert!(
            population.len() <= 21 && k <= 5 && k <= population.len(),
            "only small samples are reproduced"
        );
        let mut pool = population.to_vec();
        let n = pool.len();
        (0..k)
            .map(|i| {
                let j = self.below(u32::try_from(n - i).unwrap_or(u32::MAX));
                let chosen = pool[j].clone();
                pool[j] = pool[n - i - 1].clone();
                chosen
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_match_cpython() {
        // Captured from CPython: random.Random(seed).sample([x for x in range(16) if x != 8], 4).
        for (seed, expected) in [
            ("0", [14, 6, 13, 15]),
            ("1", [2, 10, 13, 1]),
            ("2", [14, 15, 0, 1]),
            ("4711", [2, 14, 7, 12]),
            ("79228162514264337593543950337", [1, 6, 4, 15]),
            // random.seed(int) seeds by abs(n): CPython gives these for the negatives too.
            ("-3", [3, 10, 9, 2]),
            ("3", [3, 10, 9, 2]),
            ("-1", [2, 10, 13, 1]),
            ("-79228162514264337593543950337", [1, 6, 4, 15]),
            ("007", [5, 2, 6, 11]),
            (" +7 ", [5, 2, 6, 11]),
        ] {
            let pool: Vec<u8> = (0..16).filter(|x| *x != 8).collect();
            let mut random = PythonRandom::from_decimal(seed).expect("seed");
            assert_eq!(random.sample(&pool, 4), expected, "seed {seed}");
        }
    }

    #[test]
    fn integers_read_like_python_int() {
        for (text, normalised) in [
            ("007", Some("7")),
            ("-3", Some("-3")),
            (" +7 ", Some("7")),
            ("1_000", Some("1000")),
            ("-0", Some("0")),
            ("0_7", Some("7")),
            ("1__0", None),
            ("_1", None),
            ("1_", None),
            ("", None),
            ("--1", None),
            ("0x10", None),
            ("7.0", None),
        ] {
            assert_eq!(int_text(text).as_deref(), normalised, "{text:?}");
        }
        assert_eq!(
            PythonRandom::from_decimal("x").err().as_deref(),
            Some("invalid literal for int() with base 10: 'x'")
        );
    }
}
