# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Failure messages from command output: the first reason first, a bounded tail, no secrets."""

import os
import re

BACKTRACE = "Stack backtrace:"
SECRET_NAME = re.compile(r"PASSWORD|SECRET|TOKEN|ACCESS_KEY|DATABASE_URL")
MINIMUM_SECRET = 8
TOKENS = (
    re.compile(r"eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]+"),
    re.compile(r"(?i)(bearer\s+)[A-Za-z0-9._~+/-]{20,}"),
)
# Credential fields whose name alone the publication scanner refuses, so the value and the separator go.
FIELDS = (
    (re.compile(r'"(access_token|refresh_token|id_token)"\s*:\s*"[^"]*"'), r'"\1" <redacted>'),
    (re.compile(r"(?i)x-hasura-admin-secret\s*[\"':=]\s*[\"']?[^\s\"',}]*[\"']?"), "x-hasura-admin-secret <redacted>"),
    (re.compile(r"(KEYCLOAK_SESSION|KEYCLOAK_IDENTITY|AUTH_SESSION_ID)=[^;\s]*"), r"\1 <redacted>"),
)


def error_head(output):
    """Lines that carry an error, each with the reason lines that follow it.

    harvest answers with the Debug form of the error, so a reason such as an invalid slate's
    "- <reason>" follows on its own line (sequent-core/src/slates/election.rs:40-46). A
    message ends at a blank line unless anyhow's "Caused by:" follows; a stack backtrace
    runs to the next blank line and is left out.
    """
    kept, state = [], None
    for line in output.splitlines():
        if line.strip() == BACKTRACE:
            state = "backtrace"
        elif not line.strip():
            state = "gap" if state == "message" else None
        elif state == "backtrace":
            continue
        elif "Error" in line or (state == "gap" and line.strip() == "Caused by:"):
            kept.append(line)
            state = "message"
        elif state == "message":
            kept.append(line)
        else:
            state = None
    return kept


def without_backtraces(output):
    kept, inside = [], False
    for line in output.splitlines():
        if line.strip() == BACKTRACE:
            inside = True
        elif inside and not line.strip():
            inside = False
        elif not inside:
            kept.append(line)
    return "\n".join(kept)


def redact(text, environ=os.environ):
    """Mask tokens and the values of the environment's credential variables."""
    for name, value in environ.items():
        if SECRET_NAME.search(name) and len(value) >= MINIMUM_SECRET:
            text = text.replace(value, "<redacted>")
    text = TOKENS[0].sub("<redacted token>", text)
    text = TOKENS[1].sub(r"\1<redacted token>", text)
    for pattern, replacement in FIELDS:
        text = pattern.sub(replacement, text)
    return text


def summary(output, head_limit=4000, tail_limit=1200):
    """The error chain's head first, then the end of the output without backtraces.

    Redaction comes before either cut, so a cut never leaves part of a secret behind.
    """
    output = redact(output)
    head = "\n".join(error_head(output))
    if len(head) > head_limit:
        head = head[:head_limit] + "\n[...]"
    tail = without_backtraces(output).strip()
    if len(tail) > tail_limit:
        tail = "[...]\n" + tail[-tail_limit:]
    parts = [head] if head else []
    if tail and tail not in head:
        parts.append(tail)
    return "\n--- end of the output ---\n".join(parts)
