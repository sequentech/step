# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""How the browser lane names what it saw, so cases can compare literal text."""

import re
import urllib.parse

from scripts.e2e.robot.battery.common.product import product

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


# The ballot box's short Ballot ID: Crockford base32, two groups of four
# (packages/ui-core/src/services/ballotId.ts:8-36).
SHORT_ID = re.compile(r"(?<![0-9A-Z-])([0-9A-HJKMNP-TV-Z]{4}-[0-9A-HJKMNP-TV-Z]{4})(?![0-9A-Z-])")


def ballot_id(text):
    """The ballot ID inside "Your Ballot ID: <id>" or a bare receipt value: the long ballot hash
    (lower case) or, with signed receipts, the ballot box's short ID (upper case)."""
    found = HEX_ID.findall(text.lower()) + SHORT_ID.findall(text.upper())
    if len(found) != 1:
        raise AssertionError(f"Expected one ballot ID in {text!r}, found {len(found)}")
    return found[0]


def ballot_id_kind(ballot):
    return "ballot box" if SHORT_ID.fullmatch(ballot) else "ballot hash"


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


ORDINALS = {"first": 1, "second": 2, "third": 3}


def _listed(items):
    return ", ".join(items) if items else "none"


def decoded_reading(contest, names):
    """One decoded contest of the audit tool as the literal texts the ballot cases expect.

    `names` maps the contest's stored candidate ids to English names; ranks count from 1.
    """
    named = {cid: names.get(cid, cid) for cid in contest["selected_candidate_ids"]}
    ranked = sorted(contest["ranks"].items(), key=lambda item: (item[1], names.get(item[0], item[0])))
    flags = [
        label
        for label, key in (
            ("blank", "is_blank_ballot"),
            ("explicitly invalid", "is_explicit_invalid"),
            ("declined", "is_decline_to_vote"),
        )
        if contest[key]
    ]
    return {
        "selected": ", ".join(sorted(named.values())) or "nobody",
        "ranks": _listed([f"{names.get(cid, cid)} {rank + 1}" for cid, rank in ranked]),
        "flags": _listed(flags),
        "errors": _listed(sorted(contest["invalid_errors"])),
        "alerts": _listed(sorted(contest["invalid_alerts"])),
        "write_ins": _listed(sorted(f"{names.get(cid, cid)}: {text}" for cid, text in contest["write_ins"].items())),
    }


# P8: the stories quote the OVCS portal's English texts; another product's portal words the
# same message its own way. OVCS reads them unchanged.
PORTAL_TEXTS = {
    "release-10.1": {
        # votingScreen.nonVotedDialog.title (voting-portal translations/en.ts:72 on 10.1, :279 on OVCS)
        "Your vote is invalid or blank": "Invalid or blank vote",
        # errors.explicit.alert (ui-core translations/en.ts:137 on 10.1; voting-portal en.ts:631 on OVCS)
        "This selection will be counted as an invalid vote": "Selection marked will be considered invalid vote.",
    },
}


def portal_text(text, name=None):
    """`text`, quoted as the OVCS portal words it, as the product under test words it."""
    for ovcs, own in PORTAL_TEXTS.get(product() if name is None else name, {}).items():
        text = text.replace(ovcs, own)
    return text


def next_outcome(dialog_title, can_continue):
    """What pressing Next led to: the review, or a validation dialog the voter may or may not pass."""
    if dialog_title is None:
        return "the review"
    if can_continue:
        return f'a warning "{dialog_title}" the voter may continue past'
    return f'a refusal "{dialog_title}"'


def require_marked(names, checked, wanted):
    """Every wanted name is a candidate on the screen, and the marked ones are exactly those.
    Names are compared as written: a selection never passes by marking nothing."""
    missing = sorted(set(wanted) - set(names))
    if missing:
        raise AssertionError(f"No candidate named {missing} on the voting screen, which lists {names}")
    if sorted(checked) != sorted(wanted):
        raise AssertionError(f"The voting screen has {sorted(checked)} marked, expected {sorted(wanted)}")
