// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Python's `difflib.get_close_matches`, for the "closest case names" hints:
//! `SequenceMatcher` with no junk function and its automatic junk heuristic.

use std::collections::HashMap;

/// `SequenceMatcher(None, a, b)` over characters, as far as `ratio` needs it.
struct Matcher<'a> {
    a: &'a [char],
    b: &'a [char],
    b2j: HashMap<char, Vec<usize>>,
}

impl<'a> Matcher<'a> {
    fn new(a: &'a [char], b: &'a [char]) -> Self {
        let mut b2j: HashMap<char, Vec<usize>> = HashMap::new();
        for (index, c) in b.iter().enumerate() {
            b2j.entry(*c).or_default().push(index);
        }
        // autojunk: in a sequence of 200 or more, an element of more than 1% + 1 is popular.
        let n = b.len();
        if n >= 200 {
            let limit = n / 100 + 1;
            b2j.retain(|_, places| places.len() <= limit);
        }
        Self { a, b, b2j }
    }

    /// `find_longest_match(alo, ahi, blo, bhi)` without junk: the earliest longest block.
    fn longest(&self, alo: usize, ahi: usize, blo: usize, bhi: usize) -> (usize, usize, usize) {
        let (mut besti, mut bestj, mut bestsize) = (alo, blo, 0);
        let mut j2len: HashMap<usize, usize> = HashMap::new();
        for i in alo..ahi {
            let mut next: HashMap<usize, usize> = HashMap::new();
            if let Some(places) = self.b2j.get(&self.a[i]) {
                for &j in places {
                    if j < blo {
                        continue;
                    }
                    if j >= bhi {
                        break;
                    }
                    let k = j
                        .checked_sub(1)
                        .and_then(|before| j2len.get(&before))
                        .copied()
                        .unwrap_or(0)
                        + 1;
                    next.insert(j, k);
                    if k > bestsize {
                        besti = i + 1 - k;
                        bestj = j + 1 - k;
                        bestsize = k;
                    }
                }
            }
            j2len = next;
        }
        // Popular elements were left out of b2j: extend the block over equal ones.
        while besti > alo && bestj > blo && self.a[besti - 1] == self.b[bestj - 1] {
            besti -= 1;
            bestj -= 1;
            bestsize += 1;
        }
        while besti + bestsize < ahi
            && bestj + bestsize < bhi
            && self.a[besti + bestsize] == self.b[bestj + bestsize]
        {
            bestsize += 1;
        }
        (besti, bestj, bestsize)
    }

    /// The characters of every matching block, as `get_matching_blocks` finds them.
    fn matches(&self) -> usize {
        let mut queue = vec![(0, self.a.len(), 0, self.b.len())];
        let mut total = 0;
        while let Some((alo, ahi, blo, bhi)) = queue.pop() {
            let (i, j, k) = self.longest(alo, ahi, blo, bhi);
            if k > 0 {
                total += k;
                if alo < i && blo < j {
                    queue.push((alo, i, blo, j));
                }
                if i + k < ahi && j + k < bhi {
                    queue.push((i + k, ahi, j + k, bhi));
                }
            }
        }
        total
    }
}

fn ratio(matches: usize, length: usize) -> f64 {
    if length == 0 {
        1.0
    } else {
        2.0 * matches as f64 / length as f64
    }
}

/// `difflib.get_close_matches(word, possibilities, n, cutoff)`: the best
/// matches, best first (ties by the larger text, as `heapq.nlargest` breaks them).
pub fn close_matches(word: &str, possibilities: &[String], n: usize, cutoff: f64) -> Vec<String> {
    let b: Vec<char> = word.chars().collect();
    let mut b_counts: HashMap<char, usize> = HashMap::new();
    for c in &b {
        *b_counts.entry(*c).or_default() += 1;
    }
    let mut scored: Vec<(f64, &String)> = Vec::new();
    for possibility in possibilities {
        let a: Vec<char> = possibility.chars().collect();
        let length = a.len() + b.len();
        // real_quick_ratio, then quick_ratio, then ratio.
        if ratio(a.len().min(b.len()), length) < cutoff {
            continue;
        }
        let mut available = b_counts.clone();
        let mut common = 0;
        for c in &a {
            if let Some(count) = available.get_mut(c) {
                if *count > 0 {
                    *count -= 1;
                    common += 1;
                }
            }
        }
        if ratio(common, length) < cutoff {
            continue;
        }
        let score = ratio(Matcher::new(&a, &b).matches(), length);
        if score >= cutoff {
            scored.push((score, possibility));
        }
    }
    scored.sort_by(|x, y| y.0.total_cmp(&x.0).then_with(|| y.1.cmp(x.1)));
    scored
        .into_iter()
        .take(n)
        .map(|(_, text)| text.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn matches_python_examples() {
        // The examples of Python's documentation.
        assert_eq!(
            close_matches("appel", &words(&["ape", "apple", "peach", "puppy"]), 3, 0.6),
            ["apple", "ape"]
        );
        assert_eq!(
            close_matches(
                "wheel",
                &words(&[
                    "if", "while", "with", "except", "finally", "def", "class", "for", "else"
                ]),
                3,
                0.6
            ),
            ["while"]
        );
        assert!(close_matches("apple", &words(&["xyz"]), 3, 0.6).is_empty());
    }

    #[test]
    fn ties_keep_the_larger_text_first() {
        assert_eq!(
            close_matches("ab", &words(&["ac", "ad", "ae", "af"]), 3, 0.5),
            ["af", "ae", "ad"]
        );
    }
}
