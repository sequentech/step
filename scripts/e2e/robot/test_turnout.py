# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

import unittest

from scripts.e2e.robot.PluralityElection import PluralityElection


class TurnoutKeywordTests(unittest.TestCase):
    def test_two_blanks_are_already_among_the_three_valid_votes(self):
        election = PluralityElection()
        election.electorate = 5
        stored = {
            "eligible": 5,
            "total_votes": 4,
            "total_valid_votes": 3,
            "total_blank_votes": 2,
            "total_invalid_votes": 1,
        }
        election.results = {"contests": [stored]}
        election.check_turnout(valid=3, blank=2, invalid=1)

        stored["total_votes"] = 6
        with self.assertRaises(AssertionError):
            election.check_turnout(valid=3, blank=2, invalid=1)
