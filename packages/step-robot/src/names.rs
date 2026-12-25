// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Keyword and variable names: normalization, BDD prefixes and embedded arguments.

use regex::{Regex, RegexBuilder};

/// Robot's name normalization: case, spaces and underscores are ignored.
pub fn normalize(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace() && *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// The name without a leading `Given`, `When`, `Then`, `And` or `But`, if it has one.
pub fn strip_bdd_prefix(name: &str) -> Option<&str> {
    let (prefix, rest) = name.split_once(' ')?;
    ["given", "when", "then", "and", "but"]
        .iter()
        .any(|bdd| prefix.eq_ignore_ascii_case(bdd))
        .then_some(rest)
        .filter(|rest| !rest.is_empty())
}

/// Finds the end of a `{...}` group that starts at `open`, honouring nesting and escapes.
pub fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut escaped = false;
    for (index, character) in text.char_indices().skip_while(|(i, _)| *i < open) {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Pattern matching one Robot variable in a keyword name, so embedded arguments accept it.
const VARIABLE_PATTERN: &str = r"[$@&%]\{[^{}]*(?:\{[^{}]*\}[^{}]*)*\}(?:\[[^\]]*\])*";

/// A keyword name with `${name}` or `${name:pattern}` placeholders.
#[derive(Debug, Clone)]
pub struct Embedded {
    /// Argument names, in order.
    pub names: Vec<String>,
    /// The custom pattern of each argument, if one was given.
    pub patterns: Vec<Option<Regex>>,
    /// Matches a whole call name; one group per argument.
    regex: Regex,
}

impl Embedded {
    /// Parses a keyword name. Returns `None` when the name has no embedded arguments.
    ///
    /// # Errors
    /// When a custom pattern is not a valid regular expression.
    pub fn parse(name: &str) -> Result<Option<Self>, String> {
        let mut names = Vec::new();
        let mut patterns = Vec::new();
        let mut regex = String::from("^");
        let mut rest_start = 0;
        let mut search = 0;
        while let Some(found) = name.get(search..).and_then(|tail| tail.find("${")) {
            let start = search + found;
            if is_escaped(name, start) {
                search = start + 2;
                continue;
            }
            let Some(end) = matching_brace(name, start + 1) else {
                break;
            };
            let inner = &name[start + 2..end];
            let (arg, custom) = match inner.split_once(':') {
                Some((arg, pattern)) => (arg.trim(), Some(pattern)),
                None => (inner.trim(), None),
            };
            regex.push_str(&regex::escape(&name[rest_start..start]));
            match custom {
                Some(pattern) => {
                    let pattern = non_capturing(pattern);
                    regex.push_str(&format!("((?:{pattern})|{VARIABLE_PATTERN})"));
                    let anchored = RegexBuilder::new(&format!("^(?:{pattern})$"))
                        .case_insensitive(true)
                        .build()
                        .map_err(|error| {
                            format!("Invalid embedded argument pattern {pattern:?}: {error}")
                        })?;
                    patterns.push(Some(anchored));
                }
                None => {
                    regex.push_str("(.*?)");
                    patterns.push(None);
                }
            }
            names.push(arg.to_string());
            rest_start = end + 1;
            search = end + 1;
        }
        if names.is_empty() {
            return Ok(None);
        }
        regex.push_str(&regex::escape(&name[rest_start..]));
        regex.push('$');
        let regex = RegexBuilder::new(&regex)
            .case_insensitive(true)
            .dot_matches_new_line(true)
            .build()
            .map_err(|error| format!("Invalid embedded keyword name {name:?}: {error}"))?;
        Ok(Some(Self {
            names,
            patterns,
            regex,
        }))
    }

    /// The text of each argument when `call` matches this name.
    pub fn captures(&self, call: &str) -> Option<Vec<String>> {
        let captures = self.regex.captures(call)?;
        Some(
            (1..=self.names.len())
                .map(|index| {
                    captures
                        .get(index)
                        .map(|m| m.as_str().to_string())
                        .unwrap_or_default()
                })
                .collect(),
        )
    }

    /// Whether `call` matches this name.
    pub fn matches(&self, call: &str) -> bool {
        self.regex.is_match(call)
    }
}

/// Turns capturing groups in a custom pattern into non-capturing ones.
fn non_capturing(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut escaped = false;
    let mut chars = pattern.chars().peekable();
    while let Some(character) = chars.next() {
        if escaped {
            escaped = false;
            out.push(character);
            continue;
        }
        match character {
            '\\' => {
                escaped = true;
                out.push(character);
            }
            '(' if chars.peek() != Some(&'?') => out.push_str("(?:"),
            _ => out.push(character),
        }
    }
    out
}

/// Whether the character at `index` is preceded by an odd number of backslashes.
pub fn is_escaped(text: &str, index: usize) -> bool {
    text.get(..index)
        .map(|before| before.chars().rev().take_while(|c| *c == '\\').count() % 2 == 1)
        .unwrap_or(false)
}

/// The suite name Robot derives from a file or directory name.
pub fn suite_name(stem: &str) -> String {
    let without_prefix = match stem.split_once("__") {
        Some((prefix, rest))
            if !prefix.is_empty() && prefix.chars().all(|c| c.is_ascii_digit()) =>
        {
            rest
        }
        _ => stem,
    };
    let name = without_prefix.replace('_', " ").trim().to_string();
    if name.chars().any(char::is_uppercase) {
        name
    } else {
        python_title(&name)
    }
}

/// Python's `str.title()`.
fn python_title(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut previous_cased = false;
    for character in text.chars() {
        if previous_cased {
            out.extend(character.to_lowercase());
        } else {
            out.extend(character.to_uppercase());
        }
        previous_cased = character.is_alphabetic();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_like_robot() {
        assert_eq!(normalize("Apply Fixture_Settings"), "applyfixturesettings");
        assert_eq!(strip_bdd_prefix("Given a voter"), Some("a voter"));
        assert_eq!(strip_bdd_prefix("Givena voter"), None);
    }

    #[test]
    fn embedded_arguments_match_text_and_variables() {
        let embedded =
            Embedded::parse(r"a synthetic election event with ${count:\d+} eligible voters")
                .expect("valid")
                .expect("embedded");
        assert_eq!(
            embedded.captures("A synthetic election event with 12 eligible voters"),
            Some(vec!["12".to_string()])
        );
        assert!(embedded.matches("a synthetic election event with ${n} eligible voters"));
        assert!(!embedded.matches("a synthetic election event with many eligible voters"));

        let setting = Embedded::parse(r#"the ${owner} setting "${path}" is ${value}"#)
            .expect("valid")
            .expect("embedded");
        assert_eq!(
            setting.captures(r#"the election setting "a.b" is ${limit}"#),
            Some(vec!["election".into(), "a.b".into(), "${limit}".into()])
        );
    }

    #[test]
    fn suite_names_follow_robot() {
        assert_eq!(suite_name("access-family"), "Access-Family");
        assert_eq!(suite_name("contest_marks_rules"), "Contest Marks Rules");
        assert_eq!(suite_name("01__first_suite"), "First Suite");
        assert_eq!(suite_name("MixedCase"), "MixedCase");
    }
}
