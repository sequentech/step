# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Ballot meaning keywords over the `battery_audit_ballot` example.

Every observation comes from the product's code run by the example: publication
(`create_ballot_style`), the voting screen rules, encryption, ciphertext
verification, trustee decryption and decoding. This library only builds the
synthetic voter selections, runs the example and compares its answers with the
literal expectations of the `.robot` files. It never logs the private key, the
randomness or the revealed plaintext of a ballot.
"""

import json
import os
import subprocess
import tempfile
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library

from scripts.e2e.robot.battery.common.product import is_ovcs

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]
FIXTURE = HERE / "fixtures" / "town-hall.json"
EXAMPLE = "battery_audit_ballot"
TIMEOUT_SECONDS = 120
NOT_REACHED = "-"
STOPPED = "must change the ballot"
NOT_SHOWN = "not shown"
# Not a setting: what the voting portal does with an empty ballot under the
# row's settings (VotingScreen.tsx isBlankBallotsPolicyEnabled), stated per row.
PORTAL_BLANK_MARK = "portal marks an empty ballot wholly blank"

SETTINGS = {
    "blank votes": "contest blank_vote_policy (Mayor and Council)",
    "invalid votes": "Mayor invalid_vote_policy",
    "whole blank ballots": "election blank_ballots_policy",
    "decline": "election decline_to_vote_policy",
    "encryption": "event contest_encryption_policy",
}

# Display-only presentation settings whose own effect the portal stream observes
# (battery/portal/evidence.json, PC-03, PC-04c, PC-08, PC-08a, PC-08b).
BACKGROUND = {
    "candidate order": ("alphabetical", "custom"),
    "Mayor listing": ("A first", "B first"),
    "audit button": ("show", "show-in-help"),
    "cast confirmation": ("off", "on"),
}
BACKGROUND_REFERENCE = (
    ("candidate order", "custom"),
    ("Mayor listing", "A first"),
    ("audit button", "show"),
    ("cast confirmation", "off"),
)


def example_binary():
    candidates = [
        os.environ.get("STEP_BALLOT_AUDIT_BIN"),
        os.environ.get("STEP_E2E_BIN_DIR")
        and str(Path(os.environ["STEP_E2E_BIN_DIR"]) / EXAMPLE),
        str(ROOT / ".cache/battery-target/debug/examples" / EXAMPLE),
    ]
    for candidate in candidates:
        if candidate and Path(candidate).is_file():
            return candidate
    raise AssertionError(
        f"No {EXAMPLE} binary. Build it from packages/ with: cargo build --locked "
        f"-p sequent-core --features default_features --example {EXAMPLE}"
    )


def run_example(command, request):
    """Runs one command; returns its `result`. Fails on a non-zero exit."""
    with tempfile.TemporaryDirectory(prefix="ballot-audit-") as directory:
        request_path = Path(directory) / "request.json"
        out_path = Path(directory) / "response.json"
        request_path.write_text(json.dumps(request))
        process = subprocess.run(
            [example_binary(), command, "--in", str(request_path), "--out", str(out_path)],
            capture_output=True,
            text=True,
            timeout=TIMEOUT_SECONDS,
        )
        if process.returncode != 0:
            detail = out_path.read_text() if out_path.is_file() else ""
            raise AssertionError(
                f"{EXAMPLE} {command} exited {process.returncode}: "
                f"{detail[-400:]} {process.stderr[-400:]}"
            )
        document = json.loads(out_path.read_text())
    if not document.get("ok"):
        raise AssertionError(f"{EXAMPLE} {command}: {document.get('error')}")
    return document["result"]


def expected_ballot_key(rows, public_key):
    """The key a style published with `public_key` carries.

    `create_ballot_style` (sequent-core ballot_style.rs) writes a real key with
    `is_demo` false. On OVCS it also names the election's key ceremony and the
    PublicKeyConfig (ballot.rs) also serialises `configuration_id`, which the tool
    leaves unset (windmill fills it from the DKG board). Encryption then derives
    the context from the key ceremony, so the fixture election must name one.
    The release 10.1 PublicKeyConfig has only `public_key` and `is_demo`.
    """
    if not is_ovcs():
        return {"public_key": public_key, "is_demo": False}
    return {
        "public_key": public_key,
        "is_demo": False,
        "keys_ceremony_id": rows["election"].get("keys_ceremony_id"),
        "configuration_id": None,
    }


# EOverVotePolicy values (sequent-core ballot.rs). Publication packs contests in the
# expanded-capacity layout when any contest allows over-votes, otherwise legacy
# (ballot_style.rs resolve_multi_contest_encoding_mode).
OVER_VOTE_POLICIES = (
    "allowed",
    "allowed-with-msg",
    "allowed-with-msg-and-alert",
    "not-allowed-with-msg-and-alert",
    "not-allowed-with-msg-and-disable",
)


def apply_over_votes(rows, policy):
    """Sets the over-vote policy of every contest of the fixture rows."""
    if policy not in OVER_VOTE_POLICIES:
        raise AssertionError(f"Unknown over-vote policy {policy!r}")
    for contest in rows["contests"]:
        contest["presentation"]["over_vote_policy"] = policy


def english_name(item):
    i18n = ((item.get("presentation") or {}).get("i18n") or {}).get("en") or {}
    return item.get("name") or i18n.get("name")


def _equal(actual, expected, description):
    if actual != expected:
        raise AssertionError(f"{description}: expected {expected!r}, got {actual!r}")


@library(scope="TEST")
class BallotAudit:
    def __init__(self):
        self.rows = None
        self.style = None
        self.private_key = None
        self.selection = None
        self.screen = None
        self.encrypted = None
        self.voter = None

    # Configuration and publication

    @keyword("the town hall ballot is published with")
    def publish(self, **row):
        """Applies the five settings to the fixture rows and publishes them.

        An optional `over-votes` entry sets every contest's over-vote policy; the
        fixture's own is `allowed`.
        """
        background = row.pop("background", None)
        over_votes = row.pop("over-votes", None)
        settings = {key: value for key, value in row.items() if key != PORTAL_BLANK_MARK}
        _equal(sorted(settings), sorted(SETTINGS), "Ballot settings given")
        rows = json.loads(FIXTURE.read_text())
        if background:
            self._apply_background(rows, background)
        if over_votes:
            apply_over_votes(rows, over_votes)
        for contest in rows["contests"]:
            contest["presentation"]["blank_vote_policy"] = settings["blank votes"]
        mayor = self._row_contest(rows, "Mayor")
        mayor["presentation"]["invalid_vote_policy"] = settings["invalid votes"]
        election = rows["election"]["presentation"]
        election["blank_ballots_policy"] = settings["whole blank ballots"]
        election["decline_to_vote_policy"] = settings["decline"]
        rows["election_event"]["presentation"]["contest_encryption_policy"] = settings[
            "encryption"
        ]
        keys = run_example("keygen", {})
        self.private_key = keys["private_key"]
        published = run_example("publish", {**rows, "public_key": keys["public_key"]})
        if published["refusal"]:
            raise AssertionError(f"Publication was refused: {published['refusal']}")
        self.style = published["ballot_style"]
        self.rows = rows
        self._check_published(settings, keys["public_key"])
        if over_votes:
            _equal(
                sorted({c["presentation"].get("over_vote_policy") for c in self.style["contests"]}),
                [over_votes],
                "Over-vote policy read back from the published ballot style",
            )

    @keyword("the town hall ballot is published under the background")
    def publish_with_background(self, settings, background):
        """Publishes the five settings with the background, then the reference background.

        Fails unless the published style carries every background value and differs
        from the reference publication, so a dropped write cannot pass.
        """
        reference = dict(BACKGROUND_REFERENCE)
        self.publish(**{**settings, "background": reference})
        reference_style = self.style
        self.publish(**{**settings, "background": background})
        effective = self._published_background()
        _equal(effective, dict(background), "Background read back from the published ballot style")
        changed = sorted(k for k in BACKGROUND if background[k] != reference[k])
        differing = sorted(
            k for k in BACKGROUND
            if self._published_background(reference_style)[k] != effective[k]
        )  # fmt: skip
        _equal(differing, changed, "Background settings that differ from the reference publication")
        if not changed:
            raise AssertionError("The background equals the reference background")
        logger.info(
            "Background read back from the published ballot style: "
            + "; ".join(f"{k} = {effective[k]}" for k in BACKGROUND)
            + f". Differs from the reference in: {', '.join(changed)}."
        )

    @keyword("the town hall ballot is published with the reference background")
    def publish_reference(self, settings):
        reference = dict(BACKGROUND_REFERENCE)
        self.publish(**{**settings, "background": reference})
        _equal(self._published_background(), reference, "Reference background read back")
        logger.info(
            "Reference background read back from the published ballot style: "
            + "; ".join(f"{k} = {v}" for k, v in reference.items())
        )

    def _published_background(self, style=None):
        style = style or self.style
        contests = {english_name(c): c for c in style["contests"]}
        mayor = {english_name(c): c for c in contests["Mayor"]["candidates"]}
        orders = sorted({str(c["presentation"].get("candidates_order")) for c in contests.values()})
        positions = tuple(mayor[name]["presentation"].get("sort_order") for name in ("A", "B"))
        confirm = style["election_presentation"].get("cast_vote_confirm")
        election = style["election_presentation"]
        return {
            "candidate order": orders[0] if len(orders) == 1 else "/".join(orders),
            "Mayor listing": {(1, 2): "A first", (2, 1): "B first"}.get(positions, str(positions)),
            "audit button": str(election.get("audit_button_cfg")),
            "cast confirmation": {True: "on", False: "off"}.get(confirm, "unset"),
        }

    def _apply_background(self, rows, background):
        for contest in rows["contests"]:
            contest["presentation"]["candidates_order"] = background["candidate order"]
        mayor = self._row_contest(rows, "Mayor")
        positions = {"A first": (1, 2), "B first": (2, 1)}[background["Mayor listing"]]
        for candidate in rows["candidates"]:
            if candidate["contest_id"] == mayor["id"] and english_name(candidate) in ("A", "B"):
                candidate["presentation"]["sort_order"] = positions[english_name(candidate) == "B"]
        election = rows["election"]["presentation"]
        election["audit_button_cfg"] = background["audit button"]
        election["cast_vote_confirm"] = background["cast confirmation"] == "on"

    def _check_published(self, settings, public_key):
        style = self.style
        effective = {
            "blank votes": sorted(
                {c["presentation"]["blank_vote_policy"] for c in style["contests"]}
            ),
            "invalid votes": self._contest("Mayor")["presentation"]["invalid_vote_policy"],
            "whole blank ballots": style["election_presentation"]["blank_ballots_policy"],
            "decline": style["election_presentation"]["decline_to_vote_policy"],
            "encryption": style["election_event_presentation"]["contest_encryption_policy"],
        }
        expected = {**settings, "blank votes": [settings["blank votes"]]}
        _equal(effective, expected, "Settings read back from the published ballot style")
        _equal(style["public_key"], expected_ballot_key(self.rows, public_key), "Ballot key")
        logger.info(
            "Published ballot style: "
            + "; ".join(f"{SETTINGS[k]} = {effective[k]}" for k in SETTINGS)
            + f"; packed layout mode = {style.get('multi_contest_encoding_mode')}."
        )

    @keyword(
        "Ada's same selection should encode ${verdict} with \"${setting}\" ${first} and ${second}"
    )
    def packed_pair(self, verdict, setting, first, second, **base):
        """Publishes twice, changing only `setting`, and compares the packed plaintexts."""
        intention = {"Mayor": "A", "Council": "X"}
        inputs = []
        for value in (first, second):
            if setting in SETTINGS:
                self.publish(**{**base, setting: value})
            else:
                background = {**dict(BACKGROUND_REFERENCE), setting: value}
                self.publish(**{**base, "background": background})
                _equal(self._published_background()[setting], value, f"{setting} read back")
            self.mark("Ada", intention)
            inputs.append({"ballot_style": self.style, "selections": self.selection})
        result = run_example("packed_plaintexts_equal", {"first": inputs[0], "second": inputs[1]})
        if result["refusal"]:
            raise AssertionError(f"The packed encoder refused: {result['refusal']}")
        actual = "the same" if result["equal"] else "differently"
        logger.info(
            f"Packed plaintexts of Ada's selection with {setting} {first} / {second}: "
            f"{actual}."
        )
        _equal(actual, verdict, f"Packed plaintexts with {setting} {first} and {second}")

    @keyword("the published ballot style should use the ${mode} packed layout")
    def check_encoding_mode(self, mode):
        _equal(self.style.get("multi_contest_encoding_mode"), mode, "Packed layout mode")

    @staticmethod
    def _row_contest(rows, name):
        (contest,) = [c for c in rows["contests"] if english_name(c) == name]
        return contest

    def _contest(self, name):
        (contest,) = [c for c in self.style["contests"] if english_name(c) == name]
        return contest

    def _contest_name(self, contest_id):
        (contest,) = [c for c in self.style["contests"] if c["id"] == contest_id]
        return english_name(contest)

    def _candidate_names(self, contest_id):
        (contest,) = [c for c in self.style["contests"] if c["id"] == contest_id]
        return {c["id"]: english_name(c) for c in contest["candidates"]}

    # Voter actions

    @keyword("${voter} marks the ballot as intended")
    def mark(self, voter, intention, wholly_blank="no"):
        """Builds the selection the voting portal holds for this intention.

        `intention` maps a contest to a candidate name, to `invalid` (the
        contest's explicit invalid mark), or to nothing. `decline=yes` is the
        start screen's decline (`setAllBallotSelectionsDeclineToVote`).
        `wholly_blank=yes` is the review step's whole-ballot blank mark
        (`setAllBallotSelectionsBlankBallot`).
        """
        self.voter = voter
        decline = intention.get("decline") == "yes"
        # The portal marks a ballot wholly blank only when every contest is
        # left empty; any other intention keeps the mark clear.
        if decline or any(intention.values()):
            wholly_blank = "no"
        selection = []
        for contest in self.style["contests"]:
            choice = "" if decline else intention.get(english_name(contest), "")
            selection.append(
                {
                    "contest_id": contest["id"],
                    "is_explicit_invalid": choice == "invalid",
                    "is_decline_to_vote": decline,
                    "is_blank_ballot": wholly_blank == "yes",
                    "invalid_errors": [],
                    "invalid_alerts": [],
                    "choices": [
                        {
                            "id": candidate["id"],
                            "selected": 0 if english_name(candidate) == choice else -1,
                            "write_in_text": None,
                        }
                        for candidate in contest["candidates"]
                    ],
                }
            )
        self.selection = selection
        logger.info(f"{voter}'s intention: {dict(intention)}; wholly blank mark: {wholly_blank}.")

    @keyword("the voting screen should say")
    def check_screen(self, expected):
        if expected == NOT_SHOWN:
            self.screen = None
            logger.info("A decline goes from the start screen to review without the voting screen.")
            return
        unmarked = [
            {**contest, "is_blank_ballot": False, "is_decline_to_vote": False}
            for contest in self.selection
        ]
        screen = run_example("screen", {"ballot_style": self.style, "selections": unmarked})
        if screen["refusal"]:
            raise AssertionError(
                f"The voting screen could not encode the ballot: {screen['refusal']}"
            )
        actual = (
            STOPPED
            if screen["next_refused"]
            else "warned" if screen["warning_dialog"] else "continues"
        )
        self.screen = actual
        logger.info(
            f"Voting screen: next refused={screen['next_refused']}, "
            f"warning dialog={screen['warning_dialog']}."
        )
        _equal(actual, expected, f"{self.voter}'s voting screen")

    @keyword("the ballot should be")
    def check_encryption(self, expected):
        if expected == NOT_REACHED:
            _equal(self.screen, STOPPED, "Reason no ballot is encrypted")
            self.encrypted = None
            return
        result = run_example(
            "encrypt", {"ballot_style": self.style, "selections": self.selection}
        )
        if result["encrypted"]:
            actual = "accepted"
            self.encrypted = result
        else:
            actual = "refused"
            self.encrypted = None
            logger.info(f"The encoder refused the ballot: {result['refusal']}")
        logger.info(f"Encrypted with the {result['layout']} layout.")
        if expected.startswith("refused: "):
            _equal(actual, "refused", f"{self.voter}'s ballot")
            reason = expected.split(": ", 1)[1]
            if reason not in result["refusal"]:
                raise AssertionError(
                    f"Refusal should mention {reason!r}, got {result['refusal']!r}"
                )
        else:
            _equal(actual, expected, f"{self.voter}'s ballot")

    def _describe(self, contest):
        names = self._candidate_names(contest["contest_id"])
        text = ", ".join(sorted(names[i] for i in contest["selected_candidate_ids"])) or "nothing"
        if contest["is_explicit_invalid"]:
            text += " + invalid mark"
        for kind in ("errors", "alerts"):
            keys = [k.removeprefix("errors.") for k in contest[f"invalid_{kind}"]]
            if keys:
                text += f"; {kind}: " + ", ".join(keys)
        return text

    @staticmethod
    def _marks(contests):
        declined = {c["is_decline_to_vote"] for c in contests}
        blank = {c["is_blank_ballot"] for c in contests}
        if len(declined) > 1 or len(blank) > 1:
            return "mixed"
        if declined == {True}:
            return "declined"
        return "whole blank" if blank == {True} else "none"

    def _meaning(self, contests):
        meaning = {self._contest_name(c["contest_id"]): self._describe(c) for c in contests}
        meaning["marks"] = self._marks(contests)
        return meaning

    @keyword("the opened ballot should read")
    def check_opened(self, **expected):
        if all(value == NOT_REACHED for value in expected.values()):
            _equal(self.encrypted, None, "Opened ballot")
            return
        ballot = self.encrypted["auditable_ballot"]
        verified = run_example(
            "verify",
            {
                "auditable_ballot": ballot,
                "ballot_style": self.style,
                "expected_ballot_id": self.encrypted["ballot_id"],
            },
        )
        _equal(verified["ciphertext_verified"], True, "Ciphertext matches its opening")
        _equal(verified["ballot_id_matches_file"], True, "Recomputed ballot ID")
        _equal(verified["ballot_style_matches"], True, "Embedded ballot style")
        _equal(verified["decode_error"], None, "Decoding the opened ballot")
        opened = self._meaning(verified["contests"])
        logger.info(f"Opened challenge ballot reads: {opened}")
        _equal(opened, expected, f"{self.voter}'s opened challenge ballot")

        decrypted = run_example(
            "decrypt", {"auditable_ballot": ballot, "private_key": self.private_key}
        )
        _equal(decrypted["plaintexts_match"], True, "Trustee decryption equals the opening")
        _equal(decrypted["decode_error"], None, "Decoding the decrypted ballot")
        counted = self._meaning(decrypted["contests"])
        logger.info(f"Decrypted with the trustee key, the ballot reads: {counted}")
        _equal(counted, expected, f"{self.voter}'s decrypted ballot")

        tampered = run_example("tamper", {"auditable_ballot": ballot, "part": "plaintext"})
        check = run_example("verify", {"auditable_ballot": tampered["auditable_ballot"]})
        _equal(check["ciphertext_verified"], False, "A ballot whose opening was changed")

    # Audit verification controls

    @keyword("${voter} encrypts a challenge ballot")
    def encrypt_challenge(self, voter):
        self.voter = voter
        self.encrypted = run_example(
            "encrypt", {"ballot_style": self.style, "selections": self.selection}
        )
        _equal(self.encrypted["encrypted"], True, f"{voter}'s ballot encrypted")

    @keyword("the challenge ballot with its ${part} changed should not verify")
    def tampered_fails(self, part):
        tampered = run_example(
            "tamper", {"auditable_ballot": self.encrypted["auditable_ballot"], "part": part}
        )
        check = run_example("verify", {"auditable_ballot": tampered["auditable_ballot"]})
        _equal(check["ciphertext_verified"], False, f"Ballot with changed {part}")
        logger.info(f"Verification of the changed ballot: {check['verification_error']}")

    @keyword("the challenge ballot should verify with the ballot ID it was given")
    def untampered_verifies(self):
        check = run_example(
            "verify",
            {
                "auditable_ballot": self.encrypted["auditable_ballot"],
                "expected_ballot_id": self.encrypted["ballot_id"],
            },
        )
        _equal(
            (check["ciphertext_verified"], check["ballot_id_matches_expected"]),
            (True, True),
            "Unchanged ballot verification and ballot ID",
        )

    @keyword("the challenge ballot should be in the ${layout} layout")
    def check_layout(self, layout):
        """Layout of the encrypted file itself: one string of packed contests or a list."""
        opened = run_example("verify", {"auditable_ballot": self.encrypted["auditable_ballot"]})
        _equal(opened["layout"], layout, "Layout of the encrypted ballot file")

    @keyword("a different trustee key should not decrypt the challenge ballot")
    def wrong_key(self):
        other = run_example("keygen", {})
        result = run_example(
            "decrypt",
            {
                "auditable_ballot": self.encrypted["auditable_ballot"],
                "private_key": other["private_key"],
            },
        )
        _equal(result["plaintexts_match"], False, "Decryption with another key")
