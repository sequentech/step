// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Failure messages from command output: the first reason first, a bounded
//! tail, no secrets. Ported from `scripts/e2e/journeys/diagnostics.py`.

use std::sync::LazyLock;

use regex::Regex;

const BACKTRACE: &str = "Stack backtrace:";
const MINIMUM_SECRET: usize = 8;

#[allow(clippy::expect_used)]
fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid pattern")
}

static SECRET_NAME: LazyLock<Regex> =
    LazyLock::new(|| regex("PASSWORD|SECRET|TOKEN|ACCESS_KEY|DATABASE_URL"));
static JWT: LazyLock<Regex> =
    LazyLock::new(|| regex(r"eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]+"));
static BEARER: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)(bearer\s+)[A-Za-z0-9._~+/-]{20,}"));
static FIELDS: LazyLock<[(Regex, &'static str); 3]> = LazyLock::new(|| {
    [
        (
            regex(r#""(access_token|refresh_token|id_token)"\s*:\s*"[^"]*""#),
            r#""$1" <redacted>"#,
        ),
        (
            regex(r#"(?i)x-hasura-admin-secret\s*["':=]\s*["']?[^\s"',}]*["']?"#),
            "x-hasura-admin-secret <redacted>",
        ),
        (
            regex(r"(KEYCLOAK_SESSION|KEYCLOAK_IDENTITY|AUTH_SESSION_ID)=[^;\s]*"),
            "$1 <redacted>",
        ),
    ]
});

/// Lines that carry an error, each with the reason lines that follow it.
pub fn error_head(output: &str) -> Vec<String> {
    #[derive(PartialEq)]
    enum State {
        None,
        Backtrace,
        Gap,
        Message,
    }
    let mut kept = Vec::new();
    let mut state = State::None;
    for line in crate::libraries::py::splitlines(output) {
        let stripped = line.trim();
        if stripped == BACKTRACE {
            state = State::Backtrace;
        } else if stripped.is_empty() {
            state = if state == State::Message {
                State::Gap
            } else {
                State::None
            };
        } else if state == State::Backtrace {
            continue;
        } else if line.contains("Error") || (state == State::Gap && stripped == "Caused by:") {
            kept.push(line.to_string());
            state = State::Message;
        } else if state == State::Message {
            kept.push(line.to_string());
        } else {
            state = State::None;
        }
    }
    kept
}

fn without_backtraces(output: &str) -> String {
    let mut kept = Vec::new();
    let mut inside = false;
    for line in crate::libraries::py::splitlines(output) {
        if line.trim() == BACKTRACE {
            inside = true;
        } else if inside && line.trim().is_empty() {
            inside = false;
        } else if !inside {
            kept.push(line);
        }
    }
    kept.join("\n")
}

/// Masks tokens and the values of the environment's credential variables.
pub fn redact(text: &str) -> String {
    let mut text = text.to_string();
    for (name, value) in std::env::vars() {
        if SECRET_NAME.is_match(&name) && value.chars().count() >= MINIMUM_SECRET {
            text = text.replace(&value, "<redacted>");
        }
    }
    let text = JWT.replace_all(&text, "<redacted token>");
    let mut text = BEARER
        .replace_all(&text, "${1}<redacted token>")
        .into_owned();
    for (pattern, replacement) in FIELDS.iter() {
        text = pattern.replace_all(&text, *replacement).into_owned();
    }
    text
}

fn cut_head(text: &str, limit: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    (chars.len() > limit).then(|| chars[..limit].iter().collect())
}

/// The error chain's head first, then the end of the output without backtraces.
pub fn summary(output: &str) -> String {
    summary_within(output, 4000, 1200)
}

/// [`summary`] with the head cut at `head_limit` and the tail at `tail_limit`
/// characters. Redaction comes before either cut, so a cut never leaves part
/// of a secret behind.
pub fn summary_within(output: &str, head_limit: usize, tail_limit: usize) -> String {
    let output = redact(output);
    let mut head = error_head(&output).join("\n");
    if let Some(cut) = cut_head(&head, head_limit) {
        head = format!("{cut}\n[...]");
    }
    let mut tail = without_backtraces(&output).trim().to_string();
    let count = tail.chars().count();
    if count > tail_limit {
        tail = format!(
            "[...]\n{}",
            tail.chars().skip(count - tail_limit).collect::<String>()
        );
    }
    let mut parts = Vec::new();
    if !head.is_empty() {
        parts.push(head.clone());
    }
    if !tail.is_empty() && !head.contains(&tail) {
        parts.push(tail);
    }
    parts.join("\n--- end of the output ---\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{fragments_left, in_child, SYNTHETIC_JWT, SYNTHETIC_SECRET};
    use std::ffi::OsStr;

    #[test]
    fn keeps_errors_with_their_reasons() {
        let output = "ok\nError: refused\n- reason\n\nCaused by:\n  inner\nStack backtrace:\n  0: x\n\nafter";
        assert_eq!(
            error_head(output),
            ["Error: refused", "- reason", "Caused by:", "  inner"]
        );
        assert_eq!(
            without_backtraces(output),
            "ok\nError: refused\n- reason\n\nCaused by:\n  inner\nafter"
        );
    }

    #[test]
    fn redacts_tokens_and_fields() {
        let text =
            r#"{"access_token": "abc"} Bearer abcdefghijklmnopqrstuvwxyz KEYCLOAK_SESSION=xyz;"#;
        assert_eq!(
            redact(text),
            r#"{"access_token" <redacted>} Bearer <redacted token> KEYCLOAK_SESSION <redacted>;"#
        );
    }

    // Ported from FailureSummaryTests and SeveralElectionsTests in scripts/e2e/test_robot.py.

    fn failure_output() -> String {
        let mut output = String::from(
            "Importing the election event\nError: Failed to create election event\n\nCaused by:\n    \
             0: Invalid slate configuration: candidate 'c1' is in slates 'blue' and 'green'\n\n\
             Stack backtrace:\n",
        );
        for n in 0..400 {
            output.push_str(&format!(
                "  {n}: frame::number_{n}\n             at /rust/src/f.rs:{n}:5\n"
            ));
        }
        output.push_str(
            "\nRequest sent with Authorization: Bearer abcdefghijklmnopqrstuvwxyz0123456789\n\
             token eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJyb2JvdCJ9.c2lnbmF0dXJl and password SyntheticPass123\n",
        );
        output
    }

    const PROBE_PASSWORD: &str = "SyntheticPass123";

    #[test]
    fn the_first_reason_leads_even_after_a_long_backtrace() {
        let env = [("ROBOT_PROBE_PASSWORD", OsStr::new(PROBE_PASSWORD))];
        if !in_child(
            module_path!(),
            "the_first_reason_leads_even_after_a_long_backtrace",
            &env,
        ) {
            return;
        }
        let text = summary_within(&failure_output(), 4000, 400);
        assert!(
            text.starts_with(
                "Error: Failed to create election event\nCaused by:\n    0: Invalid slate"
            ),
            "{text}"
        );
        assert!(!text.contains("frame::number_"));
        assert!(text.chars().count() < 1200);
    }

    #[test]
    fn tokens_and_credential_values_are_masked() {
        let env = [("ROBOT_PROBE_PASSWORD", OsStr::new(PROBE_PASSWORD))];
        if !in_child(
            module_path!(),
            "tokens_and_credential_values_are_masked",
            &env,
        ) {
            return;
        }
        let text = summary_within(&failure_output(), 4000, 400);
        for secret in [
            "abcdefghijklmnopqrstuvwxyz0123456789",
            "eyJhbGciOiJIUzI1NiJ9",
            PROBE_PASSWORD,
        ] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        assert!(text.contains("Bearer <redacted token>"));
        assert!(text.contains("password <redacted>"));
    }

    #[test]
    fn a_secret_straddling_either_cut_leaves_no_fragment() {
        let env = [("ROBOT_PROBE_SECRET", OsStr::new(SYNTHETIC_SECRET))];
        if !in_child(
            module_path!(),
            "a_secret_straddling_either_cut_leaves_no_fragment",
            &env,
        ) {
            return;
        }
        let prefix = "Error: refused\n- ";
        let head = format!(
            "{prefix}{}{SYNTHETIC_SECRET}\n",
            "a".repeat(300 - prefix.len() - 8)
        );
        let tail = format!("later line {SYNTHETIC_SECRET}{}\n", "b".repeat(92));
        let output = format!("{head}{tail}");
        assert!(output[..300].contains(&SYNTHETIC_SECRET[..8]));
        let text = summary_within(&output, 300, 100);
        assert!(text.contains("[...]"));
        assert_eq!(
            fragments_left(&text, SYNTHETIC_SECRET),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_token_straddling_the_tail_cut_leaves_no_segment() {
        let output = format!("Error: refused\n\nsent {SYNTHETIC_JWT}{}\n", "c".repeat(60));
        let text = summary_within(&output, 4000, 70);
        for segment in SYNTHETIC_JWT.split('.') {
            assert_eq!(fragments_left(&text, segment), Vec::<String>::new());
        }
    }

    #[test]
    fn a_long_head_is_cut_but_never_dropped() {
        let mut output = String::from("Error: first reason\n");
        for n in 0..2000 {
            output.push_str(&format!("- detail {n}\n"));
        }
        let text = summary_within(&output, 300, 100);
        assert!(
            text.starts_with("Error: first reason\n- detail 0"),
            "{text}"
        );
        assert!(text.contains("[...]"));
    }

    #[test]
    fn an_import_refusal_keeps_the_reason_lines_and_drops_the_backtrace() {
        let output = "Importing the election event\n\
            Error! Failed to create election event: Error checking import: Invalid slate configuration:\n\
            - election e1: sequent.slates.slates[1].members: candidate 'c1' is in slates 'blue' and 'green'\n\
            \n\
            Stack backtrace:\n   \
            0: anyhow::error::<impl core::convert::From<E> for anyhow::Error>::from\n             \
            at /rust/src/backtrace.rs:12:5\n   \
            1: windmill::services::import::import_election_event::validate_imported_slates\n";
        assert_eq!(
            error_head(output),
            [
                "Error! Failed to create election event: Error checking import: Invalid slate configuration:",
                "- election e1: sequent.slates.slates[1].members: candidate 'c1' is in slates 'blue' and 'green'",
            ]
        );
        assert_eq!(error_head("Importing\nDone"), Vec::<String>::new());
        assert_eq!(
            error_head("Error: refused\n\nCaused by:\n    0: bad key\nlater\n\nnext command"),
            ["Error: refused", "Caused by:", "    0: bad key", "later"]
        );
        assert_eq!(
            error_head("Error: refused\n\nnext command\n"),
            ["Error: refused"]
        );
    }
}
