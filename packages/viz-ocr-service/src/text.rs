// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Text normalisation (printed NFKC upper form, folded ASCII form) and fuzzy matching.

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// NFKC, uppercase, keep letters/space/hyphen/apostrophe, collapse spaces.
pub fn norm_name(s: &str) -> String {
    let up: String = s.nfkc().collect::<String>().to_uppercase();
    let kept: String = up
        .chars()
        .map(|c| {
            if c.is_alphabetic() || c == '\'' || c == '-' {
                c
            } else {
                ' '
            }
        })
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Strip diacritics (Ñ -> N) after NFD; uppercase.
pub fn fold(s: &str) -> String {
    let t: String = s.nfd().filter(|c| !is_combining_mark(*c)).collect();
    t.nfc().collect::<String>().to_uppercase()
}

/// `fold(norm_name(s))` without spaces: the key used to compare names.
pub fn key(s: &str) -> String {
    fold(&norm_name(s)).replace(' ', "")
}

/// Levenshtein distance on chars.
pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Longest common subsequence length (for the Indel distance).
fn lcs(a: &[char], b: &[char]) -> usize {
    let mut prev = vec![0usize; b.len() + 1];
    let mut cur = vec![0usize; b.len() + 1];
    for ca in a {
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = if ca == cb {
                prev[j] + 1
            } else {
                prev[j + 1].max(cur[j])
            };
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn ratio_chars(a: &[char], b: &[char]) -> f64 {
    let total = a.len() + b.len();
    if total == 0 {
        return 100.0;
    }
    200.0 * lcs(a, b) as f64 / total as f64
}

/// rapidfuzz `fuzz.ratio`: normalised Indel similarity, 0..100.
pub fn ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    ratio_chars(&a, &b)
}

/// rapidfuzz-like `fuzz.partial_ratio`: best ratio of the shorter string against
/// every window of the longer one (windows clipped at both ends).
pub fn partial_ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (s, l) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if s.is_empty() {
        return if l.is_empty() { 100.0 } else { 0.0 };
    }
    let n = s.len();
    let mut best = 0.0f64;
    let start = -(n as isize) + 1;
    for off in start..(l.len() as isize) {
        let lo = off.max(0) as usize;
        let hi = ((off + n as isize) as usize).min(l.len());
        if hi <= lo {
            continue;
        }
        best = best.max(ratio_chars(&s, &l[lo..hi]));
        if best >= 100.0 {
            break;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_and_fold() {
        assert_eq!(norm_name("  dela  cruz-1 "), "DELA CRUZ-");
        assert_eq!(norm_name("Peña"), "PEÑA");
        assert_eq!(fold("PEÑA"), "PENA");
        assert_eq!(fold("Cañete"), "CANETE");
        assert_eq!(key("De León"), "DELEON");
        assert_eq!(norm_name("SAN_TOS"), "SAN TOS");
    }

    #[test]
    fn distances() {
        assert_eq!(levenshtein("PHL", "PHI"), 1);
        assert_eq!(levenshtein("SANTOS", "SANTOS"), 0);
        assert!((ratio("ABCD", "ABCD") - 100.0).abs() < 1e-9);
        assert!((ratio("ABCD", "ABCE") - 75.0).abs() < 1e-9);
        assert!((partial_ratio("CRUZ", "DELACRUZJUAN") - 100.0).abs() < 1e-9);
    }
}
