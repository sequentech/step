// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `BallotBackgrounds`: adds one case per seeded background to the suite that
//! imports it.
//!
//! The seed (`${BACKGROUND_SEED}`) picks [`BACKGROUND_COUNT`] backgrounds from
//! the fixed list of every combination of [`BACKGROUND`] except the reference
//! one. The same seed always gives the same cases, the same ones the Python
//! library gave.

use super::python_random::{self, PythonRandom};
use crate::exec::SuiteStart;
use crate::library::{Library, LibraryDef, Scope};
use crate::value::Value;

/// The default seed when `${BACKGROUND_SEED}` is not set.
pub const DEFAULT_SEED: &str = "1";
/// Cases added per run.
pub const BACKGROUND_COUNT: usize = 4;
/// The keyword each case calls.
pub const CASE_KEYWORD: &str = "Every voter's ballot means the same under the background";

/// The display-only settings and their values, in order.
pub const BACKGROUND: [(&str, [&str; 2]); 4] = [
    ("candidate order", ["alphabetical", "custom"]),
    ("Mayor listing", ["A first", "B first"]),
    ("audit button", ["show", "show-in-help"]),
    ("cast confirmation", ["off", "on"]),
];

/// The reference background every case is compared with.
pub const BACKGROUND_REFERENCE: [(&str, &str); 4] = [
    ("candidate order", "custom"),
    ("Mayor listing", "A first"),
    ("audit button", "show"),
    ("cast confirmation", "off"),
];

/// `int(seed)` for the seed variable, as a decimal; the error is Python's `ValueError` text.
///
/// # Errors
/// When the value is not an integer as `int()` reads it.
pub fn seed_int(value: &Value) -> Result<String, String> {
    match value {
        Value::Int(number) => Ok(number.to_string()),
        Value::Bool(flag) => Ok(i64::from(*flag).to_string()),
        Value::Float(number) if number.is_finite() => Ok(format!("{}", number.trunc() as i128)),
        other => {
            let text = other.to_robot_string();
            python_random::int_text(&text).ok_or_else(|| {
                format!(
                    "ValueError: invalid literal for int() with base 10: {}",
                    super::py::repr_str(&text)
                )
            })
        }
    }
}

/// The backgrounds a seed picks, each as `(setting, value)` pairs.
///
/// # Errors
/// When the seed is not an integer.
pub fn backgrounds(seed: &str) -> Result<Vec<Vec<(&'static str, &'static str)>>, String> {
    // itertools.product order: the first setting varies slowest.
    let combinations: Vec<Vec<(&'static str, &'static str)>> = (0..16usize)
        .map(|index| {
            BACKGROUND
                .iter()
                .enumerate()
                .map(|(position, (name, values))| (*name, values[(index >> (3 - position)) & 1]))
                .collect()
        })
        .collect();
    let pool: Vec<_> = combinations
        .into_iter()
        .filter(|combination| combination[..] != BACKGROUND_REFERENCE[..])
        .collect();
    Ok(PythonRandom::from_decimal(seed)?.sample(&pool, BACKGROUND_COUNT))
}

#[derive(Default)]
struct BallotBackgrounds {
    added: bool,
}

impl Library for BallotBackgrounds {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn start_suite(&mut self, suite: &mut SuiteStart<'_>) {
        if self.added {
            return;
        }
        self.added = true;
        // seed = int(BuiltIn().get_variable_value("${BACKGROUND_SEED}", DEFAULT_SEED))
        let seed = match suite.variable("BACKGROUND_SEED") {
            Some(value) => seed_int(&value),
            None => Ok(DEFAULT_SEED.to_string()),
        };
        let chosen = match seed.and_then(|seed| Ok((backgrounds(&seed)?, seed))) {
            Ok(chosen) => chosen,
            Err(error) => {
                // An invalid seed fails the suite rather than running it without its cases.
                suite.error(format!(
                    "Calling method '_start_suite' of listener 'BallotBackgrounds' failed: {error}"
                ));
                return;
            }
        };
        let (chosen, seed) = chosen;
        suite.set_metadata("Background seed", &seed);
        for (row, combination) in chosen.iter().enumerate() {
            let described: Vec<String> = combination
                .iter()
                .map(|(name, value)| format!("{name} {value}"))
                .collect();
            suite.add_test(
                format!(
                    "Seed {seed} background {}: every voter's ballot means the same with {}",
                    row + 1,
                    described.join(", ")
                ),
                vec![
                    "lane-core".into(),
                    "family:ballot-background".into(),
                    "layer:core-library".into(),
                    format!("seed:{seed}"),
                ],
                CASE_KEYWORD,
                combination
                    .iter()
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect(),
            );
        }
        suite.info(format!(
            "Background seed {seed}; replay with --variable BACKGROUND_SEED:{seed}"
        ));
    }
}

/// The library definition.
pub fn library() -> LibraryDef {
    LibraryDef {
        name: "BallotBackgrounds".into(),
        scope: Scope::Suite,
        create: || Box::new(BallotBackgrounds::default()),
        keywords: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_one_gives_the_python_cases() {
        let chosen = backgrounds("1").expect("seed");
        let first: Vec<_> = chosen[0].iter().map(|(_, value)| *value).collect();
        assert_eq!(first, ["alphabetical", "A first", "show-in-help", "off"]);
        let third: Vec<_> = chosen[2].iter().map(|(_, value)| *value).collect();
        assert_eq!(third, ["custom", "B first", "show", "on"]);
    }

    #[test]
    fn seeds_read_as_python_int() {
        assert_eq!(seed_int(&Value::Str("007".into())).as_deref(), Ok("7"));
        assert_eq!(seed_int(&Value::Str("-3".into())).as_deref(), Ok("-3"));
        assert_eq!(seed_int(&Value::Int(-3)).as_deref(), Ok("-3"));
        assert_eq!(
            seed_int(&Value::Str("x".into())).err().as_deref(),
            Some("ValueError: invalid literal for int() with base 10: 'x'")
        );
        // random.Random(-3) and random.Random(3) pick the same backgrounds.
        assert_eq!(backgrounds("-3"), backgrounds("3"));
        assert!(backgrounds("-3").is_ok());
    }
}
