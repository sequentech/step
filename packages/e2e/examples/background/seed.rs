// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Replay the Robot background seed exactly. Keep the decimal spelling lossless:
//! a GitHub run id already exceeds 32 bits and manual replay seeds can be larger.
use anyhow::{ensure, Result};
use std::env;

pub struct Seed {
    pub digits: String,
    pub source: &'static str,
}

impl Seed {
    pub fn read() -> Result<Self> {
        Self::resolve(
            &env::var("STEP_E2E_SEED_FLAG").unwrap_or_default(),
            &env::var("STEP_ROBOT_BACKGROUND_SEED").unwrap_or_default(),
        )
    }
    fn resolve(flag: &str, environment: &str) -> Result<Self> {
        let (raw, source) = if !flag.is_empty() {
            (flag, "flag")
        } else if !environment.is_empty() {
            (environment, "environment")
        } else {
            ("1", "default")
        };
        let value = raw.trim();
        ensure!(
            !value.is_empty() && value.len() <= 4300 && value.bytes().all(|b| b.is_ascii_digit()),
            "Expected a non-negative decimal background seed"
        );
        let normalized = value.trim_start_matches('0');
        Ok(Self {
            digits: if normalized.is_empty() {
                "0"
            } else {
                normalized
            }
            .to_owned(),
            source,
        })
    }
}

#[test]
fn flag_beats_environment_and_empty_uses_default() {
    for (flag, environment, want, source) in [
        (" 007 ", "41", "7", "flag"),
        ("", "41", "41", "environment"),
        ("", "", "1", "default"),
        ("000", "41", "0", "flag"),
    ] {
        let seed = Seed::resolve(flag, environment).unwrap();
        assert_eq!((seed.digits.as_str(), seed.source), (want, source));
    }
    for invalid in [" ", "-3", "seven", "1.5", "+1"] {
        assert!(Seed::resolve(invalid, "1").is_err());
    }
}
