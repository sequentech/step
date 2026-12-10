# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""How the browser lane names what it saw, so cases can compare literal text."""

import re
import urllib.parse

HEX_ID = re.compile(r"\b[0-9a-f]{16,}\b")
COUNT = re.compile(r"(\d+)\s+of\s+(\d+)")


def launch_options():
    """Chromium options for the lane: headless, Playwright's bundled Chromium."""
    return {"headless": True}


SECRET_MARKERS = ("code=", "state=", "token", "session_state", "password")


def capture_refusal(url, keycloak_url, password_fields):
    """Why a screenshot of this page must not be taken, or None when it may.

    Never on a Keycloak page, never with a password field on screen, never while
    the address carries OAuth parameters. The reason never repeats the URL.
    """
    page, keycloak = urllib.parse.urlsplit(url), urllib.parse.urlsplit(keycloak_url)
    if keycloak.netloc and page.netloc == keycloak.netloc:
        return "the page is served by Keycloak"
    if "/realms/" in page.path or "/protocol/openid-connect" in page.path:
        return "the page is a Keycloak realm page"
    if password_fields:
        return "a password field is on the page"
    if any(marker in (page.query + page.fragment).lower() for marker in SECRET_MARKERS):
        return "the address carries authentication parameters"
    if page.scheme not in ("http", "https"):
        return "the page is not a portal page"
    return None


def ballot_id(text):
    """The ballot ID inside "Your Ballot ID: <hex>" or a bare receipt value."""
    found = HEX_ID.findall(text.lower())
    if len(found) != 1:
        raise AssertionError(f"Expected one ballot ID in {text!r}, found {len(found)}")
    return found[0]


def audit_placement(in_action_row, in_help_dialog):
    if in_action_row and in_help_dialog:
        return "both"
    if in_action_row:
        return "action-row"
    if in_help_dialog:
        return "help-dialog"
    return "absent"


def unfilled_entry(name, count_text):
    """One line of the unfilled positions dialog, e.g. "Council seats 1 of 2"."""
    match = COUNT.search(count_text)
    if not match:
        raise AssertionError(f"No 'n of m' count in {count_text!r}")
    return f"{name.strip()} {match[1]} of {match[2]}"


def cast_dialog(kind, entries=()):
    """Describe the first thing the voter met after pressing Cast."""
    if kind == "unfilled":
        return "unfilled positions: " + "; ".join(entries)
    return {"confirm": "the cast confirmation", "none": "none"}[kind]


def decoded_meaning(contests, names):
    """Readable meaning of the decoded contests, with candidates by English name."""
    lines = []
    for contest in contests:
        selected = sorted(names.get(cid, cid) for cid in contest["selected_candidate_ids"])
        ranks = {names.get(cid, cid): rank for cid, rank in contest["ranks"].items()}
        flags = [
            label
            for label, key in (
                ("blank", "is_blank_ballot"),
                ("explicitly invalid", "is_explicit_invalid"),
                ("declined", "is_decline_to_vote"),
            )
            if contest[key]
        ]
        lines.append(
            {
                "selected": selected,
                "ranks": ranks,
                "flags": flags,
                "errors": list(contest["invalid_errors"]),
            }
        )
    return lines
