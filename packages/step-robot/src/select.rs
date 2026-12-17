// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Test selection: Robot's tag patterns and name patterns, and its time strings.

use std::time::Duration;

use regex::Regex;

use crate::names::normalize;

/// A glob pattern matched case-, space- and underscore-insensitively.
#[derive(Debug, Clone)]
pub struct Glob(Regex);

impl Glob {
    /// Compiles a Robot glob: `*`, `?` and `[chars]`.
    ///
    /// # Errors
    /// When the pattern is malformed, such as a character class with a reversed range.
    pub fn new(pattern: &str) -> Result<Self, String> {
        let mut regex = String::from("^");
        let normalized = normalize(pattern);
        let mut chars = normalized.chars().peekable();
        while let Some(character) = chars.next() {
            match character {
                '*' => regex.push_str(".*"),
                '?' => regex.push('.'),
                '[' => {
                    // As fnmatch reads a class: a leading `!` negates it, and a
                    // `]` right after the `[` (or the `!`) is a member, so
                    // `[[]` and `[]]` match a literal bracket.
                    let rest: String = chars.clone().collect();
                    match fnmatch_class(&rest) {
                        Some((class, used)) => {
                            regex.push_str(&class);
                            for _ in 0..used {
                                chars.next();
                            }
                        }
                        None => regex.push_str(&regex::escape("[")),
                    }
                }
                other => regex.push_str(&regex::escape(&other.to_string())),
            }
        }
        regex.push('$');
        Regex::new(&regex)
            .map(Self)
            .map_err(|_| format!("Invalid pattern '{pattern}'."))
    }

    /// Whether `text` matches.
    pub fn matches(&self, text: &str) -> bool {
        self.0.is_match(&normalize(text))
    }
}

/// The regex class of the fnmatch class that `rest` (what follows a `[`)
/// starts, and how many characters of `rest` it used, its `]` included;
/// `None` when no `]` closes it, so the `[` is a literal.
fn fnmatch_class(rest: &str) -> Option<(String, usize)> {
    let chars: Vec<char> = rest.chars().collect();
    let mut index = 0;
    let negated = chars.first() == Some(&'!');
    if negated {
        index += 1;
    }
    let first = index;
    while index < chars.len() && (chars[index] != ']' || index == first) {
        index += 1;
    }
    if index >= chars.len() {
        return None;
    }
    let mut class = String::from(if negated { "[^" } else { "[" });
    for &member in &chars[first..index] {
        // `-` keeps making ranges; anything else a regex class reads
        // (`[`, `]`, `\`, `^`, `&&`, `~~`) is a member.
        if member != '-' && regex_syntax_meta(member) {
            class.push('\\');
        }
        class.push(member);
    }
    class.push(']');
    Some((class, index + 1))
}

/// Whether `character` means something in a regex class.
fn regex_syntax_meta(character: char) -> bool {
    matches!(character, '[' | ']' | '\\' | '^' | '&' | '~')
}

/// A tag pattern with Robot's `AND`, `OR` and `NOT` operators.
#[derive(Debug, Clone)]
pub enum TagPattern {
    /// One glob.
    Single(Glob),
    /// All must match.
    And(Vec<TagPattern>),
    /// Any must match.
    Or(Vec<TagPattern>),
    /// `must` (if any) matches and none of `must_not` does.
    Not {
        /// The positive part, if not empty.
        must: Option<Box<TagPattern>>,
        /// The excluded parts.
        must_not: Vec<TagPattern>,
    },
}

impl TagPattern {
    /// Parses a pattern the way Robot does: `NOT` binds loosest, then `OR`, then `AND`.
    ///
    /// # Errors
    /// When one of its globs is malformed.
    pub fn new(pattern: &str) -> Result<Self, String> {
        let pattern = pattern.replace('&', "AND");
        if pattern.contains("NOT") {
            let mut parts = pattern.split("NOT");
            let must = parts.next().unwrap_or_default().trim().to_string();
            let must_not = parts
                .map(|part| TagPattern::new(part.trim()))
                .collect::<Result<_, _>>()?;
            let must = if must.is_empty() {
                None
            } else {
                Some(Box::new(TagPattern::new(&must)?))
            };
            return Ok(TagPattern::Not { must, must_not });
        }
        if pattern.contains("OR") {
            return pattern
                .split("OR")
                .map(|part| TagPattern::new(part.trim()))
                .collect::<Result<_, _>>()
                .map(TagPattern::Or);
        }
        if pattern.contains("AND") {
            return pattern
                .split("AND")
                .map(|part| TagPattern::new(part.trim()))
                .collect::<Result<_, _>>()
                .map(TagPattern::And);
        }
        Glob::new(pattern.trim()).map(TagPattern::Single)
    }

    /// Whether the tags match.
    pub fn matches(&self, tags: &[String]) -> bool {
        match self {
            TagPattern::Single(glob) => tags.iter().any(|tag| glob.matches(tag)),
            TagPattern::And(parts) => parts.iter().all(|part| part.matches(tags)),
            TagPattern::Or(parts) => parts.iter().any(|part| part.matches(tags)),
            TagPattern::Not { must, must_not } => {
                must.as_ref().is_none_or(|must| must.matches(tags))
                    && !must_not.iter().any(|part| part.matches(tags))
            }
        }
    }
}

/// Parses a Robot time string such as `10 minutes`, `1 min 30 s`, `90s`, `1:30` or `45`.
///
/// # Errors
/// When the text is not a time.
pub fn parse_time(text: &str) -> Result<Duration, String> {
    let trimmed = text.trim();
    let invalid = || format!("Invalid time string '{text}'.");
    if trimmed.contains(':') {
        let mut seconds = 0.0;
        for part in trimmed.split(':') {
            let value: f64 = part.trim().parse().map_err(|_| invalid())?;
            seconds = seconds * 60.0 + value;
        }
        return Ok(Duration::from_secs_f64(seconds));
    }
    if let Ok(seconds) = trimmed.parse::<f64>() {
        return Ok(Duration::from_secs_f64(seconds.max(0.0)));
    }
    let lowered = trimmed.to_lowercase();
    let mut total = 0.0;
    let mut rest = lowered.as_str();
    let mut any = false;
    while !rest.trim_start().is_empty() {
        rest = rest.trim_start();
        let number_end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        let number: f64 = rest[..number_end].parse().map_err(|_| invalid())?;
        rest = rest[number_end..].trim_start();
        let unit_end = rest
            .find(|c: char| !c.is_alphabetic())
            .unwrap_or(rest.len());
        let unit = &rest[..unit_end];
        rest = &rest[unit_end..];
        let factor = match unit {
            "d" | "day" | "days" => 86_400.0,
            "h" | "hour" | "hours" => 3_600.0,
            "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
            "s" | "sec" | "secs" | "second" | "seconds" | "" => 1.0,
            "ms" | "millis" | "millisecond" | "milliseconds" => 0.001,
            _ => return Err(invalid()),
        };
        total += number * factor;
        any = true;
    }
    if any {
        Ok(Duration::from_secs_f64(total))
    } else {
        Err(invalid())
    }
}

/// Formats seconds the way Robot's `secs_to_timestr` does, e.g. `1 minute 30 seconds`.
pub fn format_time(duration: Duration) -> String {
    let millis = duration.as_millis();
    let units = [
        (86_400_000u128, "day"),
        (3_600_000, "hour"),
        (60_000, "minute"),
        (1_000, "second"),
        (1, "millisecond"),
    ];
    let mut rest = millis;
    let mut parts = Vec::new();
    for (size, name) in units {
        let count = rest / size;
        rest %= size;
        if count > 0 {
            parts.push(format!(
                "{count} {name}{}",
                if count == 1 { "" } else { "s" }
            ));
        }
    }
    if parts.is_empty() {
        "0 seconds".into()
    } else {
        parts.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|tag| (*tag).to_string()).collect()
    }

    fn pattern(text: &str) -> TagPattern {
        TagPattern::new(text).expect("a valid pattern")
    }

    /// The coordinator's replay selects a case whose name has brackets with
    /// Robot's literal-bracket glob `[[]`, which step-robot refused.
    #[test]
    fn a_bracket_class_matches_a_literal_bracket_as_fnmatch_does() {
        let name = "Velvet counts [seed 30] as the reference does";
        let glob = |text: &str| Glob::new(text).expect(text);
        assert!(glob("Velvet counts [[]seed 30] as the reference does").matches(name));
        assert!(glob("*[[]seed 30[]]*").matches(name));
        assert!(glob("*[]]*").matches(name));
        assert!(!glob("*[[]seed 31]*").matches(name));
        assert!(glob("seed [!a-z]").matches("seed 3"));
        assert!(!glob("seed [!0-9]").matches("seed 3"));
        assert!(glob("a[^]b").matches("a^b"));
        assert!(glob("a[&~]b").matches("a~b"));
        // An unclosed class is a literal bracket.
        assert!(glob("a[b").matches("a[b"));
        assert!(glob("a[]").matches("a[]"));
        // A reversed range is still malformed.
        assert!(Glob::new("lane-[z-a]").is_err());
    }

    #[test]
    fn tag_patterns_follow_robot_precedence() {
        let lane = tags(&["lane-browser", "pr", "family:access"]);
        assert!(pattern("lane-browserANDpr").matches(&lane));
        assert!(!pattern("lane-coreANDpr").matches(&lane));
        assert!(pattern("lane-coreORlane-browser").matches(&lane));
        assert!(!pattern("lane-browserNOTpr").matches(&lane));
        assert!(pattern("family:*").matches(&lane));
        assert!(pattern("LANE-BROW SER").matches(&lane));
        assert!(!pattern("lane_browser").matches(&lane));
        assert!(pattern("NOTneeds-credential-issuer").matches(&lane));
        assert!(pattern("lane-[a-c]rowser").matches(&lane));
    }

    #[test]
    fn a_malformed_pattern_is_an_error_not_a_pattern_that_matches_nothing() {
        assert_eq!(
            TagPattern::new("lane-[z-a]").expect_err("a reversed range"),
            "Invalid pattern 'lane-[z-a]'."
        );
        assert!(TagPattern::new("lane-coreNOT[z-a]").is_err());
        assert!(Glob::new("Case [z-a]").is_err());
    }

    #[test]
    fn time_strings() {
        assert_eq!(
            parse_time("10 minutes").expect("ok"),
            Duration::from_secs(600)
        );
        assert_eq!(
            parse_time("1 min 30 s").expect("ok"),
            Duration::from_secs(90)
        );
        assert_eq!(parse_time("90s").expect("ok"), Duration::from_secs(90));
        assert_eq!(parse_time("1:30").expect("ok"), Duration::from_secs(90));
        assert_eq!(format_time(Duration::from_secs(90)), "1 minute 30 seconds");
        assert_eq!(format_time(Duration::from_secs(600)), "10 minutes");
        assert!(parse_time("soon").is_err());
    }
}
