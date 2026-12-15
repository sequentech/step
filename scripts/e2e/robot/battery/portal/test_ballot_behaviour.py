# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
import os
import types
import unittest
from unittest import mock

from scripts.e2e.journeys import fixtures
from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.portal import BallotBehaviour as behaviour
from scripts.e2e.robot.battery.portal import BallotLayout as layout
from scripts.e2e.robot.battery.portal import observations as seen
from scripts.e2e.robot.battery.portal import shared_events


class GoldSignInTests(unittest.TestCase):
    def setUp(self):
        self.page = mock.Mock()
        self.library = behaviour.BallotBehaviour()
        election = mock.Mock()
        election.voter.return_value = "synthetic"
        for attribute, value in (("page", self.page), ("election", election)):
            patch = mock.patch.object(behaviour.BallotBehaviour, attribute, new_callable=mock.PropertyMock,
                                      return_value=value)
            patch.start()
            self.addCleanup(patch.stop)
        login = mock.patch.object(behaviour.session, "keycloak_login")
        self.login = login.start()
        self.addCleanup(login.stop)

    def test_two_different_forms_precede_the_receipt(self):
        self.page.locator.return_value.count.return_value = 1
        with mock.patch.object(behaviour.session, "first_visible", return_value="gold password"):
            self.library.sign_in_again()
        self.assertEqual(self.login.call_args_list, [
            mock.call(self.page, {"username": "synthetic"}, "synthetic"),
            mock.call(self.page, {}, "synthetic"),
        ])

    def test_a_password_only_form_is_submitted_once(self):
        self.page.locator.return_value.count.return_value = 0
        self.library.sign_in_again()
        self.login.assert_called_once_with(self.page, {}, "synthetic")

    def test_a_refused_login_is_never_resubmitted(self):
        self.page.locator.return_value.count.return_value = 1
        with mock.patch.object(behaviour.session, "first_visible", return_value="login error"):
            with self.assertRaisesRegex(AssertionError, "realm refused"):
                self.library.sign_in_again()
        self.login.assert_called_once()


class WriteInEncodingTests(unittest.TestCase):
    def test_the_negative_control_changes_only_the_write_in_alphabet(self):
        for base32 in (True, False):
            actual = {"config": {"contests": [{"presentation": {"base32_writeins": base32}}]}, "choices": ["123"]}
            control = behaviour.other_alphabet(actual, base32)
            self.assertEqual(control["choices"], actual["choices"])
            self.assertIs(control["config"]["contests"][0]["presentation"]["base32_writeins"], not base32)
            self.assertIs(actual["config"]["contests"][0]["presentation"]["base32_writeins"], base32)
            with self.assertRaises(AssertionError):
                behaviour.other_alphabet(actual, not base32)


class Fixture(unittest.TestCase):
    def setUp(self):
        self.election = types.SimpleNamespace(
            document=fixtures.council_event("http://localhost:3000", "t"), overlay=[]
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

    @mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "ovcs"})
    def test_opening_the_kiosk_matches_each_election_even_if_rows_are_reordered(self):
        self.library.election_with_setting("Offered", "voting_channels.kiosk", "true")
        self.library.election_with_setting("Withheld", "voting_channels.kiosk", "false")
        self.library.offer_kiosk()
        offered, withheld = self.election.document["elections"]
        self.election.event = "event"
        self.election.step = mock.Mock()

        def row(election, status):
            return {"presentation": election["presentation"], "status": {"kiosk_voting_status": status}}

        rows = [row(withheld, "NOT_STARTED"), row(offered, "OPEN")]
        self.election.stored_rows = mock.Mock(return_value=rows)
        self.library._open_kiosk(self.election)
        self.election.stored_rows.assert_called_with("election", "presentation status")
        for wrong in (
            [row(withheld, "OPEN"), row(offered, "NOT_STARTED")],
            [row(withheld, "OPEN"), row(offered, "OPEN")],
            [row(offered, "OPEN")],
            [],
        ):
            self.election.stored_rows.return_value = wrong
            with self.assertRaises(AssertionError):
                self.library._open_kiosk(self.election)

    @mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "release-10.1"})
    def test_release_opens_the_kiosk_channel_in_every_election(self):
        self.library.election_with_setting("Offered", "voting_channels.kiosk", "true")
        self.library.election_with_setting("Withheld", "voting_channels.kiosk", "false")
        self.library.offer_kiosk()
        self.election.event = "event"
        self.election.step = mock.Mock()
        self.election.stored_rows = mock.Mock(
            return_value=[{"status": {"kiosk_voting_status": "OPEN"}}, {"status": {"kiosk_voting_status": "OPEN"}}]
        )
        self.library._open_kiosk(self.election)
        self.election.stored_rows.assert_called_with("election", "status")
        self.election.stored_rows.return_value = [{"status": {"kiosk_voting_status": "OPEN"}},
                                                  {"status": {"kiosk_voting_status": "NOT_STARTED"}}]
        with self.assertRaises(AssertionError):
            self.library._open_kiosk(self.election)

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

    def test_an_added_election_does_not_inherit_an_earlier_rows_settings(self):
        self.library.election_with_contest_setting("Ties warned", "presentation.duplicated_rank_policy", "allowed-warn-and-dialog")
        self.library.election_with_setting("Ties warned", "presentation.cast_vote_confirm", "true")
        self.library.plain_election("Second", "Council seats")
        pristine = fixtures.council_event("http://localhost:3000", "t")
        second = self.contest_of("Second")
        self.assertEqual(settings.read(second, "presentation.duplicated_rank_policy"),
                         settings.read(pristine["contests"][0], "presentation.duplicated_rank_policy"))
        (election,) = [e for e in self.election.document["elections"] if settings.english_name(e) == "Second"]
        self.assertEqual(settings.read(election, "presentation.cast_vote_confirm"),
                         settings.read(pristine["elections"][0], "presentation.cast_vote_confirm"))
        self.assertEqual(settings.english_name(second), "Council seats")

    def test_settings_by_election_title_reach_only_that_election(self):
        self.library.plain_election("One", "Council seats")
        self.library.plain_election("Two", "Council seats")
        self.library.candidate_setting_in("Two", "Alice", "type", "north")
        self.library.contest_setting_in("Two", "presentation.columns", "2")
        types = {(c["contest_id"], c.get("type")) for c in self.election.document["candidates"]
                 if settings.english_name(c) == "Alice"}
        self.assertEqual(types, {(self.contest_of("One")["id"], None), (self.contest_of("Two")["id"], "north")})
        self.assertEqual(settings.read(self.contest_of("Two"), "presentation.columns"), 2)
        self.assertNotEqual(settings.read(self.contest_of("One"), "presentation.columns"), 2)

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


class SharedEvent(unittest.TestCase):
    def setUp(self):
        self.addCleanup(shared_events.failed.clear)
        self.addCleanup(shared_events.ready.clear)
        patcher = mock.patch.object(behaviour, "BuiltIn")
        self.builtin = patcher.start().return_value
        self.addCleanup(patcher.stop)
        self.builtin.run_keyword.side_effect = AssertionError("import refused")
        self.library = behaviour.BallotBehaviour()

    def test_a_failed_preparation_fails_every_case_that_needs_it_with_the_reason(self):
        with mock.patch("scripts.e2e.robot.battery.common.BatteryElection.BatteryElection") as built:
            built.return_value.document = fixtures.council_event("http://localhost:3000", "t")
            with self.assertRaisesRegex(AssertionError, "shared looks event could not be prepared: .*import refused"):
                self.library.shared_event("looks", "Round icons")
            with self.assertRaisesRegex(AssertionError, "'Square icons' cannot be checked: .*import refused"):
                self.library.shared_event("looks", "Square icons")
        self.assertEqual(built.call_count, 1)
        self.assertIsNone(shared_events.building)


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
        self.assertEqual(seen.next_outcome("Your vote is invalid or blank", False), 'a refusal "Your vote is invalid or blank"')


class ProductWording(unittest.TestCase):
    """The stories quote the OVCS portal; the keywords compare the product's own wording (P8)."""

    def library(self, seen_title):
        library = behaviour.BallotBehaviour()
        library.next_seen = seen.next_outcome(seen_title, False)
        return library

    @mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "ovcs"})
    def test_ovcs_compares_the_quoted_title(self):
        self.library("Your vote is invalid or blank").check_next('a refusal "Your vote is invalid or blank"')
        with self.assertRaises(AssertionError):
            self.library("Invalid or blank vote").check_next('a refusal "Your vote is invalid or blank"')

    @mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "release-10.1"})
    def test_release_compares_its_own_title(self):
        self.library("Invalid or blank vote").check_next('a refusal "Your vote is invalid or blank"')
        with self.assertRaises(AssertionError):
            self.library("Your vote is invalid or blank").check_next('a refusal "Your vote is invalid or blank"')

    def note(self, message):
        library = behaviour.BallotBehaviour()
        library._review_notes = lambda: [{"severity": "Information", "message": message, "key": "errors.explicit.alert"}]
        return library

    @mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "release-10.1"})
    def test_release_reads_its_own_review_note(self):
        expected = dict(severity="Information", message="This selection will be counted as an invalid vote",
                        key="errors.explicit.alert")
        self.note("Selection marked will be considered invalid vote.").check_review_note(**expected)
        with self.assertRaises(AssertionError):
            self.note("This selection will be counted as an invalid vote").check_review_note(**expected)

    @mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "ovcs"})
    def test_ovcs_reads_the_quoted_review_note(self):
        expected = dict(severity="Information", message="This selection will be counted as an invalid vote")
        self.note("This selection will be counted as an invalid vote").check_review_note(**expected)


if __name__ == "__main__":
    unittest.main()
