// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The places a credential goes, matched as Python's `re.finditer` matches
//! the scanner's position patterns: they need lookarounds and backtracking
//! into an ordered alternation of secret values, which the `regex` crate does
//! not offer, so each pattern is a short sequence of elements matched by a
//! small backtracking matcher over code points.

use regex::Regex;

/// A set of characters.
#[derive(Clone, Copy)]
pub enum Class {
    /// `\s`.
    Space,
    /// `[\w.-]`.
    WordDotDash,
    /// `[\w-]`.
    WordDash,
    /// `[A-Za-z]`.
    AsciiLetter,
    /// `[:=]`.
    Assign,
    /// `["']`.
    Quote,
    /// `[\s=]`.
    SpaceOrEquals,
    /// `[^\s/@:]`.
    NotHostEnd,
    /// `[^\s:"']`.
    NotUserEnd,
    /// `[^{}]`.
    NotBrace,
    /// `-`.
    Dash,
}

/// Python's `\w` on `str` patterns.
pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Python's `\s` on `str` patterns (`str.isspace`).
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

impl Class {
    fn has(self, c: char) -> bool {
        match self {
            Class::Space => is_space(c),
            Class::WordDotDash => is_word(c) || c == '.' || c == '-',
            Class::WordDash => is_word(c) || c == '-',
            Class::AsciiLetter => c.is_ascii_alphabetic(),
            Class::Assign => c == ':' || c == '=',
            Class::Quote => c == '"' || c == '\'',
            Class::SpaceOrEquals => is_space(c) || c == '=',
            Class::NotHostEnd => !(is_space(c) || c == '/' || c == '@' || c == ':'),
            Class::NotUserEnd => !(is_space(c) || c == ':' || c == '"' || c == '\''),
            Class::NotBrace => c != '{' && c != '}',
            Class::Dash => c == '-',
        }
    }
}

/// One element of a position pattern.
pub enum Elem {
    /// Literal alternatives, tried in order; `true` ignores ASCII case.
    Lit(&'static [&'static str], bool),
    /// A repeated class: min, max, greedy.
    Rep(Class, usize, usize, bool),
    /// Alternative sequences, tried in order; `true` also allows none (greedy `?`).
    Alt(Vec<Vec<Elem>>, bool),
    /// The secret values, tried in order; the one matched is the capture.
    Value,
    /// `(?![...])`.
    NotAhead(Class),
    /// `(?<![...])`.
    NotBehind(Class),
}

/// A position pattern: its elements and a regex finding where its first element
/// can match, so only those starts are tried.
pub struct Pattern {
    elems: Vec<Elem>,
    start: Regex,
}

struct Matcher<'a> {
    text: &'a [char],
    values: &'a [Vec<char>],
}

impl Matcher<'_> {
    /// Matches `rest` (a stack of sequences, innermost last) at `pos`; on success
    /// returns the end and the value index captured.
    fn go(
        &self,
        rest: &mut Vec<&[Elem]>,
        pos: usize,
        value: Option<usize>,
    ) -> Option<(usize, Option<usize>)> {
        let Some(current) = rest.pop() else {
            return Some((pos, value));
        };
        let Some((first, tail)) = current.split_first() else {
            let found = self.go(rest, pos, value);
            rest.push(current);
            return found;
        };
        rest.push(tail);
        let found = self.elem(first, rest, pos, value);
        rest.pop();
        rest.push(current);
        found
    }

    fn elem<'e>(
        &self,
        elem: &'e Elem,
        rest: &mut Vec<&'e [Elem]>,
        pos: usize,
        value: Option<usize>,
    ) -> Option<(usize, Option<usize>)> {
        let text = self.text;
        match elem {
            Elem::Lit(options, ignore_case) => {
                for option in *options {
                    let chars: Vec<char> = option.chars().collect();
                    let end = pos + chars.len();
                    if end <= text.len()
                        && text[pos..end].iter().zip(&chars).all(|(a, b)| {
                            if *ignore_case {
                                a.to_lowercase().eq(b.to_lowercase())
                            } else {
                                a == b
                            }
                        })
                    {
                        if let Some(found) = self.go(rest, end, value) {
                            return Some(found);
                        }
                    }
                }
                None
            }
            Elem::Rep(class, min, max, greedy) => {
                let mut run = 0;
                while run < *max && pos + run < text.len() && class.has(text[pos + run]) {
                    run += 1;
                }
                if run < *min {
                    return None;
                }
                let counts: Box<dyn Iterator<Item = usize>> = if *greedy {
                    Box::new((*min..=run).rev())
                } else {
                    Box::new(*min..=run)
                };
                for count in counts {
                    if let Some(found) = self.go(rest, pos + count, value) {
                        return Some(found);
                    }
                }
                None
            }
            Elem::Alt(branches, optional) => {
                for branch in branches {
                    rest.push(branch);
                    let found = self.go(rest, pos, value);
                    rest.pop();
                    if found.is_some() {
                        return found;
                    }
                }
                if *optional {
                    return self.go(rest, pos, value);
                }
                None
            }
            Elem::Value => {
                for (index, candidate) in self.values.iter().enumerate() {
                    let end = pos + candidate.len();
                    if end <= text.len() && text[pos..end] == candidate[..] {
                        if let Some(found) = self.go(rest, end, Some(index)) {
                            return Some(found);
                        }
                    }
                }
                None
            }
            Elem::NotAhead(class) => {
                if pos < text.len() && class.has(text[pos]) {
                    None
                } else {
                    self.go(rest, pos, value)
                }
            }
            Elem::NotBehind(class) => {
                if pos > 0 && class.has(text[pos - 1]) {
                    None
                } else {
                    self.go(rest, pos, value)
                }
            }
        }
    }
}

impl Pattern {
    /// A pattern of these elements whose first element matches where `start` finds it.
    ///
    /// # Panics
    /// When `start` is not a valid regex (a programming error).
    #[allow(clippy::expect_used)]
    pub fn new(start: &str, elems: Vec<Elem>) -> Self {
        Self {
            elems,
            start: Regex::new(start).expect("valid start pattern"),
        }
    }

    /// The value indices `re.finditer` captures in `text`, in order.
    pub fn captures(&self, text: &str, values: &[Vec<char>]) -> Vec<usize> {
        if values.is_empty() {
            return Vec::new();
        }
        let chars: Vec<char> = text.chars().collect();
        // The byte offset of each character, to map the start regex's matches.
        let offsets: Vec<usize> = text.char_indices().map(|(offset, _)| offset).collect();
        let matcher = Matcher {
            text: &chars,
            values,
        };
        let mut found = Vec::new();
        let mut byte = 0;
        while byte <= text.len() {
            let Some(candidate) = self.start.find_at(text, byte) else {
                break;
            };
            let start = offsets
                .binary_search(&candidate.start())
                .unwrap_or(chars.len());
            let mut rest: Vec<&[Elem]> = vec![&self.elems];
            if let Some((end, Some(value))) = matcher.go(&mut rest, start, None) {
                found.push(value);
                // The next search starts where this match ended.
                byte = if end == start {
                    candidate.start() + chars.get(start).map_or(1, |c| c.len_utf8())
                } else {
                    offsets.get(end).copied().unwrap_or(text.len())
                };
                if end == chars.len() {
                    break;
                }
            } else {
                byte = candidate.start()
                    + text[candidate.start()..]
                        .chars()
                        .next()
                        .map_or(1, char::len_utf8);
            }
        }
        found
    }
}
