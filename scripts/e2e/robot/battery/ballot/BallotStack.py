# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Decline to vote on the isolated stack, through the voting portal's batch path.

Builds the selection the voting portal holds after "decline to vote" (every
contest marked declined, nothing selected), encrypts it with
`step-cli load encrypt` and casts it with BatteryElection's InsertCastVote.
The ballot is cast unopened.
"""

import json
import subprocess

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn


@library(scope="TEST")
class BallotStack:
    def _election(self):
        return BuiltIn().get_library_instance("BatteryElection")

    @keyword("voter ${number} submits a ballot for Alice with a legacy tracker")
    def cast_legacy(self, number):
        from scripts.e2e.robot.battery.portal import audit_tool

        election = self._election()
        (file,), _ = election.voter_files(number)
        style, _ = election.voting_portal.ballot_style(file)
        (contest,) = style["contests"]
        current = election.voting_portal.encrypt(style, {contest["id"]: ["Alice"]})
        old = audit_tool.run("legacy_tracker", {"ballot": json.loads(current["content"])}, election.cli.directory)
        if old["tracker"] == current["ballotId"]:
            raise AssertionError("A legacy ballot must have a distinct tracker")
        ballot = dict(current, content=json.dumps(old["ballot"]), ballotId=old["tracker"])
        election.submit_ballot(number, ballot)

    def _declined_ballot(self, election, style):
        portal = election.voting_portal
        selections = [
            {
                "contest_id": contest["id"],
                "is_explicit_invalid": False,
                "is_decline_to_vote": True,
                "is_blank_ballot": False,
                "invalid_errors": [],
                "invalid_alerts": [],
                "choices": [
                    {"id": candidate["id"], "selected": -1, "write_in_text": None}
                    for candidate in contest["candidates"]
                ],
            }
            for contest in style["contests"]
        ]
        style_path = portal.cli.directory / "style.json"
        choices_path = portal.cli.directory / "choices.json"
        style_path.write_text(json.dumps(style))
        choices_path.write_text(json.dumps(selections))
        result = subprocess.run(
            [str(portal.cli.binary), "load", "encrypt", str(style_path), str(choices_path), "1"],
            capture_output=True,
            text=True,
            check=False,
            env={**election.voting.ENV, "HOME": str(portal.cli.directory)},
        )
        if result.returncode != 0:
            raise AssertionError(f"step-cli load encrypt failed: {result.stderr[-500:]}")
        (line,) = result.stdout.strip().splitlines()
        return json.loads(line)

    @keyword("voter ${number:\\d+} declines to vote in the election")
    def decline(self, number):
        election = self._election()
        files, _ = election.voter_files(number)
        mine = [file for file in files if file["election_id"] == election.election]
        if len(mine) != 1:
            raise AssertionError(f"Voter {number} sees {len(mine)} published ballots")
        style, _ = election.voting_portal.ballot_style(mine[0])
        policy = style["election_presentation"].get("decline_to_vote_policy")
        layout = style["election_event_presentation"].get("contest_encryption_policy")
        if policy != "enabled" or layout != "multiple-contests":
            raise AssertionError(
                f"The voting portal offers no decline here (decline {policy}, encryption {layout})"
            )
        ballot = self._declined_ballot(election, style)
        receipt, errors = election.voting_portal.cast(election.tokens[int(number)], ballot)
        if errors or not receipt:
            raise AssertionError(f"Voter {number}'s declined ballot was refused: {errors}")
        if receipt["ballot_id"] != ballot["ballotId"]:
            raise AssertionError("The receipt names another ballot ID")
        logger.info(f"Voter {number}'s declined ballot was accepted, unopened.")
