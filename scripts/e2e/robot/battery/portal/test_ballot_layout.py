# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
import types
import unittest
from unittest import mock

from scripts.e2e.journeys import fixtures
from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.portal import BallotLayout as layout


def election():
    document = fixtures.election_event("http://localhost:3000", "t")
    return types.SimpleNamespace(document=document, overlay=[])


class Fixture(unittest.TestCase):
    def setUp(self):
        self.election = election()
        patcher = mock.patch.object(layout, "BuiltIn")
        patcher.start().return_value.get_library_instance.return_value = self.election
        self.addCleanup(patcher.stop)
        self.library = layout.BallotLayout()

    def test_second_contest_has_its_own_ids_area_link_and_candidates(self):
        self.library.add_contest("Board seats", "Dan, Eve")
        document = self.election.document
        council, board = document["contests"]
        self.assertEqual(settings.english_name(board), "Board seats")
        self.assertNotEqual(council["id"], board["id"])
        self.assertNotEqual(council["external_id"], board["external_id"])
        self.assertEqual({link["contest_id"] for link in document["area_contests"]}, {council["id"], board["id"]})
        names = {settings.english_name(c): c["contest_id"] for c in document["candidates"]}
        self.assertEqual(names, {"Alice": council["id"], "Bob": council["id"], "Carol": council["id"],
                                 "Dan": board["id"], "Eve": board["id"]})
        self.assertEqual(len({c["id"] for c in document["candidates"]}), 5)

    def test_second_election_has_its_own_external_id_contest_and_candidates(self):
        self.library.add_election("School board", "Board seats", "Dan, Eve")
        document = self.election.document
        council, board = document["elections"]
        self.assertEqual(settings.english_name(board), "School board")
        self.assertEqual(settings.english_name(council), "City council")
        self.assertNotEqual(council["id"], board["id"])
        self.assertEqual(board["external_id"], f"{council['external_id']}-2")
        contests = {settings.english_name(c): c["election_id"] for c in document["contests"]}
        self.assertEqual(contests, {"Council seats": council["id"], "Board seats": board["id"]})

    def test_explicit_invalid_option_joins_the_named_contest(self):
        self.library.add_invalid_option("Council seats", "Invalid vote")
        option = self.election.document["candidates"][-1]
        self.assertEqual(settings.english_name(option), "Invalid vote")
        self.assertIs(option["presentation"]["is_explicit_invalid"], True)
        self.assertNotIn("invalid_vote_position", option["presentation"])
        self.assertIsNone(option["type"])


class Selection(unittest.TestCase):
    def check(self, contests, selection):
        voter = types.SimpleNamespace(audit={"contests": contests})
        election = types.SimpleNamespace(
            names={"a": "Alice", "b": "Bob", "d": "Dan"},
            stored_rows=lambda kind, fields: [
                {"id": "K", "presentation": {"i18n": {"en": {"name": "Council seats"}}}},
                {"id": "L", "presentation": {"i18n": {"en": {"name": "Board seats"}}}},
            ],
        )
        with mock.patch.object(layout, "BuiltIn") as builtin:
            builtin.return_value.get_library_instance.side_effect = (
                lambda name: voter if name == "PortalVoter" else election
            )
            layout.BallotLayout().check_selection(selection)

    @staticmethod
    def contest(identifier, chosen, **flags):
        return dict(contest_id=identifier, selected_candidate_ids=chosen, is_explicit_invalid=False,
                    is_blank_ballot=False, invalid_errors=[], **flags)

    def test_exact_selection_across_contests(self):
        self.check([self.contest("K", ["a"]), self.contest("L", ["d"])],
                   "Alice in Council seats, Dan in Board seats")

    def test_an_extra_candidate_fails(self):
        with self.assertRaises(AssertionError):
            self.check([self.contest("K", ["a", "b"])], "Alice in Council seats")

    def test_a_choice_in_another_contest_fails(self):
        with self.assertRaises(AssertionError):
            self.check([self.contest("K", ["a"]), self.contest("L", ["d"])], "Alice in Council seats")

    def test_an_invalid_contest_fails(self):
        with self.assertRaises(AssertionError):
            self.check([dict(self.contest("K", ["a"]), is_explicit_invalid=True)], "Alice in Council seats")


if __name__ == "__main__":
    unittest.main()
