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
    const HEAD: usize = 4000;
    const TAIL: usize = 1200;
    let output = redact(output);
    let mut head = error_head(&output).join("\n");
    if let Some(cut) = cut_head(&head, HEAD) {
        head = format!("{cut}\n[...]");
    }
    let mut tail = without_backtraces(&output).trim().to_string();
    let count = tail.chars().count();
    if count > TAIL {
        tail = format!(
            "[...]\n{}",
            tail.chars().skip(count - TAIL).collect::<String>()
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
}
