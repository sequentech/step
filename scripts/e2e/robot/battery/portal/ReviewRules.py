# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The OVCS sequent-core decisions behind the review family, without a stack.

The ballot style is built by `create_ballot_style` (the publication function)
from the exported release fixture with the five settings written in; the
voting-screen and review checks are the ones the portal reaches through WASM.
All of it runs through the ballot stream's `battery_audit_ballot` tool.
"""

import json
import shutil
import tempfile
import uuid

from robot.api import logger
from robot.api.deco import keyword, library

from scripts.e2e.journeys import fixtures
from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.portal import audit_tool

UNDER_VOTE = "errors.implicit.underVote"
CUSTOM_POSITIONS = {"Carol": 0, "Alice": 1, "Bob": 2}


# OVCS publishes a real election key only for an election whose keys ceremony ran
# (windmill ballot_styles/ballot_style.rs:135); a ballot style with a real key and no ceremony
# is refused at encryption. A fixed synthetic ID keeps runs replayable.
KEYS_CEREMONY_ID = "7b1c0000-0000-4000-8000-0000000000e1"


def publish_request(document, public_key, style_id):
    """The publish tool's request for the fixture's one election, contest and area."""
    (election,) = document["elections"]
    (contest,) = document["contests"]
    (area,) = document["areas"]
    return {
        "style_id": style_id,
        "area": area,
        "election_event": document["election_event"],
        "election": {**election, "keys_ceremony_id": KEYS_CEREMONY_ID},
        "contests": [contest],
        "candidates": document["candidates"],
        "public_key": public_key,
    }


@library(scope="SUITE")
class ReviewRules:
    def __init__(self):
        self.private = None
        self.public_key = None
        self.style = None
        self.refusal = None
        self.screen = None

    def _directory(self):
        if self.private is None:
            self.private = tempfile.mkdtemp(prefix="review-rules-")
        return self.private

    def _public_key(self):
        if self.public_key is None:
            self.public_key = audit_tool.run("keygen", {}, self._directory())["public_key"]
        return self.public_key

    @keyword("the release publishes the council contest with")
    def publish(self, max_votes, unfilled, confirm, audit, order):
        """Author the five settings on the fixture and build the ballot style from it."""
        document = fixtures.election_event("http://127.0.0.1:3000", uuid.uuid4().hex[:12])
        (election,) = document["elections"]
        (contest,) = document["contests"]
        contest.update(min_votes=0, winning_candidates_num=1, max_votes=settings.literal(max_votes))
        contest["presentation"].update(under_vote_policy=unfilled, candidates_order=order)
        election["presentation"].update(
            cast_vote_confirm=settings.literal(confirm), audit_button_cfg=audit
        )
        for candidate in document["candidates"]:
            position = CUSTOM_POSITIONS[fixtures.display_name(candidate)]
            candidate["presentation"]["sort_order"] = position
        result = audit_tool.run(
            "publish", publish_request(document, self._public_key(), str(uuid.uuid4())), self._directory()
        )
        self.style, self.refusal = result.get("ballot_style"), result.get("refusal")
        self.contest_id = contest["id"]
        self.names = {c["id"]: fixtures.display_name(c) for c in document["candidates"]}

    @keyword("the ballot style should carry")
    def check_style(self, **expected):
        if self.style is None:
            raise AssertionError(f"No ballot style was built: {self.refusal}")
        for path, value in expected.items():
            actual = settings.read(self.style, path)
            if actual != settings.literal(value):
                raise AssertionError(f"Ballot style {path} is {settings.show(actual)}, expected {value}")

    @keyword("the voter selects only ${names}")
    def select(self, names):
        wanted = {name.strip() for name in names.split(",")}
        (contest,) = self.style["contests"]
        selection = {
            "contest_id": contest["id"],
            "is_explicit_invalid": False,
            "is_decline_to_vote": False,
            "is_blank_ballot": False,
            "invalid_errors": [],
            "invalid_alerts": [],
            "choices": [
                {
                    "id": c["id"],
                    "selected": 0 if self.names[c["id"]] in wanted else -1,
                    "write_in_text": None,
                }
                for c in contest["candidates"]
            ],
        }
        self.screen = audit_tool.run(
            "screen", {"ballot_style": self.style, "selections": [selection]}, self._directory()
        )

    @keyword("at Next the voting screen should show ${expected}")
    def check_next(self, expected):
        if self.screen["refusal"]:
            raise AssertionError(f"The selection was refused: {self.screen['refusal']}")
        if self.screen["next_refused"]:
            actual = "a refusal to continue"
        elif self.screen["warning_dialog"]:
            actual = "a warning"
        else:
            actual = "no warning"
        if actual != expected:
            raise AssertionError(f"At Next the voting screen shows {actual}, expected {expected}")

    @keyword("the council contest should be ${expected} by the under-vote check")
    def check_flag(self, expected):
        (contest,) = self.screen["contests"]
        actual = "flagged" if UNDER_VOTE in contest["invalid_alerts"] else "not flagged"
        logger.info(f"Alerts {json.dumps(contest['invalid_alerts'])}, errors {json.dumps(contest['invalid_errors'])}")
        if actual != expected:
            raise AssertionError(f"The checker flags the contest as {actual}, expected {expected}")
        if contest["invalid_errors"]:
            raise AssertionError(f"Unexpected ballot errors {contest['invalid_errors']}")

    @keyword('publishing should be refused, naming "${text}"')
    def check_refused(self, text):
        if self.refusal is None:
            raise AssertionError("The ballot style was built")
        if text not in self.refusal:
            raise AssertionError(f"The refusal does not name {text!r}: {self.refusal}")
        logger.info(f"Refused: {self.refusal}")

    @keyword("remove the private rule files")
    def cleanup(self):
        if self.private is not None:
            shutil.rmtree(self.private, ignore_errors=True)
            self.private = None
