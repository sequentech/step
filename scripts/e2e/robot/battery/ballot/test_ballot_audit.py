# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Pure checks of BallotAudit: what the published ballot style must carry."""

import json
import os
import unittest
from unittest import mock

from scripts.e2e.robot.battery.ballot.BallotAudit import (
    FIXTURE,
    apply_over_votes,
    expected_ballot_key,
)


@mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "ovcs"})
class BallotKey(unittest.TestCase):
    """OVCS PublicKeyConfig (sequent-core ballot.rs) serialises four fields."""

    def test_the_town_hall_key_names_its_key_ceremony(self):
        # Windmill publishes a real (non-demo) key only for an election whose key
        # ceremony ran (windmill ballot_styles/ballot_style.rs), and OVCS encryption
        # refuses a real key with neither a ceremony nor a configuration id
        # (sequent-core encrypt.rs ballot_configuration_id).
        rows = json.loads(FIXTURE.read_text())
        self.assertEqual(
            expected_ballot_key(rows, "pk"),
            {"public_key": "pk", "is_demo": False,
             "keys_ceremony_id": "7b1c0000-0000-4000-8000-0000000000e1",
             "configuration_id": None},
        )  # fmt: skip

    def test_the_key_names_the_election_key_ceremony(self):
        rows = {"election": {"id": "e", "keys_ceremony_id": "k"}}
        self.assertEqual(expected_ballot_key(rows, "pk")["keys_ceremony_id"], "k")


@mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "release-10.1"})
class ReleaseBallotKey(unittest.TestCase):
    """The release 10.1 PublicKeyConfig serialises only the key and is_demo."""

    def test_the_town_hall_key_is_the_real_key_alone(self):
        rows = json.loads(FIXTURE.read_text())
        self.assertEqual(expected_ballot_key(rows, "pk"), {"public_key": "pk", "is_demo": False})


class OverVotes(unittest.TestCase):
    """The optional over-votes setting goes to every contest of the town hall ballot."""

    def test_every_contest_gets_the_policy(self):
        rows = json.loads(FIXTURE.read_text())
        apply_over_votes(rows, "not-allowed-with-msg-and-alert")
        self.assertEqual(
            {c["presentation"]["over_vote_policy"] for c in rows["contests"]},
            {"not-allowed-with-msg-and-alert"},
        )

    def test_an_unknown_policy_is_refused(self):
        rows = json.loads(FIXTURE.read_text())
        with self.assertRaises(AssertionError):
            apply_over_votes(rows, "sometimes")


if __name__ == "__main__":
    unittest.main()
