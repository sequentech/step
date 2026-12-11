# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
import types
import unittest
from unittest import mock

from scripts.e2e.journeys import fixtures
from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.portal import BallotBehaviour as behaviour
from scripts.e2e.robot.battery.portal import BallotLayout as layout
from scripts.e2e.robot.battery.portal import observations as seen


class Fixture(unittest.TestCase):
    def setUp(self):
        self.election = types.SimpleNamespace(
            document=fixtures.election_event("http://localhost:3000", "t"), overlay=[]
        )
        libraries = {"BatteryElection": self.election}
        for module in (behaviour, layout):
            patcher = mock.patch.object(module, "BuiltIn")
            patcher.start().return_value.get_library_instance.side_effect = libraries.__getitem__
            self.addCleanup(patcher.stop)
        libraries["BallotLayout"] = layout.BallotLayout()
        self.library = behaviour.BallotBehaviour()

    def contest_of(self, title):
        (election,) = [e for e in self.election.document["elections"] if settings.english_name(e) == title]
        (contest,) = [c for c in self.election.document["contests"] if c["election_id"] == election["id"]]
        return contest

    def test_each_row_is_an_election_with_its_own_contest_value_and_external_ids(self):
        path = "presentation.blank_vote_policy"
        for title, value in (("Blank allowed", "allowed"), ("Blank warned", "warn"), ("Blank refused", "not-allowed")):
            self.library.election_with_contest_setting(title, path, value)
        document = self.election.document
        self.assertEqual([settings.english_name(e) for e in document["elections"]],
                         ["Blank allowed", "Blank warned", "Blank refused"])
        self.assertEqual(len({e["external_id"] for e in document["elections"]}), 3)
        self.assertEqual(len({c["external_id"] for c in document["contests"]}), 3)
        self.assertEqual(settings.read(self.contest_of("Blank allowed"), path), "allowed")
        self.assertEqual(settings.read(self.contest_of("Blank warned"), path), "warn")
        self.assertEqual(settings.read(self.contest_of("Blank refused"), path), "not-allowed")
        self.assertEqual(settings.english_name(self.contest_of("Blank warned")), "Blank warned seats")
        names = sorted(settings.english_name(c) for c in document["candidates"]
                       if c["contest_id"] == self.contest_of("Blank refused")["id"])
        self.assertEqual(names, ["Alice", "Bob", "Carol"])

    def test_election_rows_set_the_election_and_shared_settings_reach_every_contest(self):
        self.library.election_with_setting("Whole blank on", "presentation.blank_ballots_policy", "enabled")
        self.library.election_with_setting("Whole blank off", "presentation.blank_ballots_policy", "disabled")
        self.library.every_contest("min_votes", "0")
        values = [settings.read(e, "presentation.blank_ballots_policy") for e in self.election.document["elections"]]
        self.assertEqual(values, ["enabled", "disabled"])
        self.assertEqual([c["min_votes"] for c in self.election.document["contests"]], [0, 0])

    def test_every_contest_gets_an_explicit_invalid_option_at_the_top(self):
        self.library.election_with_contest_setting("Invalid allowed", "presentation.invalid_vote_policy", "allowed")
        self.library.election_with_contest_setting("Invalid refused", "presentation.invalid_vote_policy", "not-allowed")
        self.library.every_contest_offers("an explicit invalid", "Invalid vote")
        options = [c for c in self.election.document["candidates"] if settings.english_name(c) == "Invalid vote"]
        self.assertEqual(len(options), 2)
        self.assertEqual({c["contest_id"] for c in options}, {c["id"] for c in self.election.document["contests"]})
        for option in options:
            self.assertTrue(option["presentation"]["is_explicit_invalid"])
            self.assertEqual(option["presentation"]["invalid_vote_position"], "top")


def contest(**changes):
    decoded = {
        "contest_id": "c", "selected_candidate_ids": [], "ranks": {}, "write_ins": {},
        "is_explicit_invalid": False, "is_decline_to_vote": False, "is_blank_ballot": False,
        "invalid_errors": [], "invalid_alerts": [],
    }  # fmt: skip
    decoded.update(changes)
    return decoded


class Reading(unittest.TestCase):
    names = {"a": "Alice", "b": "Bob", "w": "Write-in"}

    def test_an_empty_contest_reads_nobody_and_none(self):
        self.assertEqual(seen.decoded_reading(contest(), self.names), {
            "selected": "nobody", "ranks": "none", "flags": "none",
            "errors": "none", "alerts": "none", "write_ins": "none",
        })  # fmt: skip

    def test_ranks_count_from_one_and_ties_are_ordered_by_name(self):
        reading = seen.decoded_reading(contest(selected_candidate_ids=["b", "a"], ranks={"b": 0, "a": 0}), self.names)
        self.assertEqual(reading["selected"], "Alice, Bob")
        self.assertEqual(reading["ranks"], "Alice 1, Bob 1")

    def test_flags_errors_alerts_and_write_ins_are_listed(self):
        reading = seen.decoded_reading(
            contest(
                selected_candidate_ids=["w"], write_ins={"w": "ZOE PARK"}, is_explicit_invalid=True,
                is_blank_ballot=True, invalid_errors=["e2", "e1"], invalid_alerts=["a1"],
            ),
            self.names,
        )  # fmt: skip
        self.assertEqual(reading["flags"], "blank, explicitly invalid")
        self.assertEqual(reading["errors"], "e1, e2")
        self.assertEqual(reading["alerts"], "a1")
        self.assertEqual(reading["write_ins"], "Write-in: ZOE PARK")


class NextOutcome(unittest.TestCase):
    def test_outcomes_read_as_the_cases_write_them(self):
        self.assertEqual(seen.next_outcome(None, False), "the review")
        self.assertEqual(seen.next_outcome("Review your ballot", True),
                         'a warning "Review your ballot" the voter may continue past')
        self.assertEqual(seen.next_outcome("Invalid or blank vote", False), 'a refusal "Invalid or blank vote"')


if __name__ == "__main__":
    unittest.main()
