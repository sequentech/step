// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Names as people write them and as documents print them.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Whether two texts say the same, whatever their case, accents, spaces and hyphens. `DELA CRUZ` is `Delacruz`, and
/// `P123-456` is `p123456`: that is how the rules of realms have always compared.
pub fn is_same(left: &str, right: &str) -> bool {
    letters(left) == letters(right)
}

fn letters(text: &str) -> String {
    let mut letters = String::with_capacity(text.len());
    for letter in text.nfkd().filter(|letter| !is_ignored(*letter)).flat_map(char::to_lowercase) {
        match letter {
            'ß' => letters.push_str("ss"),
            'æ' => letters.push_str("ae"),
            'œ' => letters.push_str("oe"),
            'þ' => letters.push_str("th"),
            other => letters.push(other),
        }
    }
    letters
}

fn is_ignored(letter: char) -> bool {
    is_combining_mark(letter)
        || letter.is_whitespace()
        || letter.is_control()
        || matches!(letter, '-' | '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{feff}')
}

/// A name as approvals compare it: capitals without accents, with single spaces. The ways to write that there is none are
/// empty.
pub fn folded(name: &str) -> String {
    let plain: String = name.nfkd().filter(|letter| !is_combining_mark(*letter)).flat_map(char::to_uppercase).collect();
    let folded = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if matches!(folded.as_str(), "_" | "-" | "N/A" | "NA") { String::new() } else { folded }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the old comparison says about each pair, as it was asked.
    #[test]
    fn texts_are_compared_as_before() {
        let same = [
            ("juán", "JUAN"),
            (" p1234567a ", "P1234567A"),
            ("DELA CRUZ", "DELACRUZ"),
            ("P123-456", "P123456"),
            ("ß", "ss"),
            ("æ", "AE"),
            ("œ", "oe"),
            ("þ", "th"),
            ("ñ", "n"),
            ("Ａ", "a"),
            ("", "-"),
            ("a\tb", "ab"),
            ("a\u{1}b", "ab"),
            ("a\u{ad}b", "ab"),
            ("a\u{2014}b", "ab"),
        ];
        for (left, right) in same {
            assert!(is_same(left, right), "{left} | {right}");
        }
        let different = [
            ("a.b", "ab"),
            ("a_b", "ab"),
            ("a'b", "ab"),
            ("a,b", "ab"),
            ("a/b", "ab"),
            ("a<b", "ab"),
            ("ø", "o"),
            ("Ł", "l"),
            ("đ", "d"),
            ("ı", "i"),
            ("1", "2"),
            ("a\u{2019}b", "a'b"),
        ];
        for (left, right) in different {
            assert!(!is_same(left, right), "{left} | {right}");
        }
    }

    #[test]
    fn names_are_folded() {
        for (name, expected) in [
            ("  peña   gómez ", "PENA GOMEZ"),
            ("n/a", ""),
            ("NA", ""),
            ("-", ""),
            ("_", ""),
            ("", ""),
            ("Nadia", "NADIA"),
        ] {
            assert_eq!(folded(name), expected, "{name}");
        }
    }
}
