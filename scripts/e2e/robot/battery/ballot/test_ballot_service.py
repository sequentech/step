# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Pure checks of BallotService: the event document and the portal-shaped selections."""

import json
import types
import unittest

from scripts.e2e.robot.battery.ballot.BallotService import BallotService, casting_voters

ROW = {
    "blank votes": "warn",
    "invalid votes": "not-allowed",
    "whole blank ballots": "enabled",
    "decline": "disabled",
    "Ada": "votes A",
    "Bo": "does not cast: the voting screen refuses the invalid mark",
    "Cy": "chooses the blank option",
    "Di": "does not cast: the ballot offers no decline",
    "Ed": "leaves Mayor empty, ballot marked wholly blank",
    "Mayor contest allow_writeins": "true",
}


def style(encryption, decline="enabled", blank_ballots="enabled"):
    return {
        "election_event_presentation": {"contest_encryption_policy": encryption},
        "election_presentation": {
            "decline_to_vote_policy": decline,
            "blank_ballots_policy": blank_ballots,
        },
        "contests": [
            {
                "id": "mayor",
                "candidates": [
                    {"id": cid, "presentation": {"i18n": {"en": {"name": name}}}}
                    for cid, name in (("a", "A"), ("b", "B"), ("blank", "Blank vote"),
                                      ("invalid", "Invalid vote"))
                ],
            }
        ],
    }


class Document(unittest.TestCase):
    def test_one_election_contest_and_four_options_per_row(self):
        service = BallotService()
        rows = {"Row 01": ROW, "Row 02": dict(ROW, decline="enabled")}
        service.build("multiple-contests", **rows)
        document = service.stack.document
        self.assertEqual(len(document["elections"]), 2)
        self.assertEqual(len(document["contests"]), 2)
        self.assertEqual(len(document["area_contests"]), 2)
        self.assertEqual(len(document["candidates"]), 8)
        self.assertEqual(
            document["election_event"]["presentation"]["contest_encryption_policy"],
            "multiple-contests",
        )
        first, second = document["elections"]
        self.assertEqual(first["presentation"]["decline_to_vote_policy"], "disabled")
        self.assertEqual(second["presentation"]["decline_to_vote_policy"], "enabled")
        contest = document["contests"][0]
        self.assertEqual(contest["election_id"], first["id"])
        self.assertEqual((contest["min_votes"], contest["max_votes"]), (0, 1))
        self.assertEqual(contest["presentation"]["blank_vote_policy"], "warn")
        self.assertEqual(contest["presentation"]["invalid_vote_policy"], "not-allowed")
        self.assertIs(contest["presentation"]["allow_writeins"], True)
        markers = {
            c["presentation"]["i18n"]["en"]["name"]: (
                c["presentation"].get("is_explicit_blank"),
                c["presentation"].get("is_explicit_invalid"),
            )
            for c in document["candidates"]
            if c["contest_id"] == contest["id"]
        }
        self.assertEqual(
            markers,
            {"A": (None, None), "B": (None, None), "Blank vote": (True, None),
             "Invalid vote": (None, True)},
        )  # fmt: skip


class Plan(unittest.TestCase):
    def test_voters_who_do_not_cast_are_left_out(self):
        self.assertEqual(casting_voters(ROW), ["Ada", "Cy", "Ed"])


class Selections(unittest.TestCase):
    def setUp(self):
        self.service = BallotService()

    def chosen(self, voter, encryption="multiple-contests", whole_blank=False):
        (contest,) = self.service._selection(voter, style(encryption), whole_blank)
        return contest, [c["id"] for c in contest["choices"] if c["selected"] == 0]

    def test_each_voter_holds_the_portal_selection(self):
        ada, chosen = self.chosen("Ada")
        self.assertEqual(chosen, ["a"])
        self.assertFalse(ada["is_explicit_invalid"] or ada["is_decline_to_vote"])
        bo, chosen = self.chosen("Bo")
        self.assertEqual((chosen, bo["is_explicit_invalid"]), ([], True))
        _, chosen = self.chosen("Cy")
        self.assertEqual(chosen, ["blank"])
        di, chosen = self.chosen("Di")
        self.assertEqual((chosen, di["is_decline_to_vote"]), ([], True))
        ed, chosen = self.chosen("Ed", whole_blank=True)
        self.assertEqual((chosen, ed["is_blank_ballot"]), ([], True))

    def test_no_decline_where_the_portal_offers_none(self):
        with self.assertRaisesRegex(AssertionError, "no decline"):
            self.chosen("Di", encryption="single-contest")
        with self.assertRaisesRegex(AssertionError, "no decline"):
            self.service._selection("Di", style("multiple-contests", decline="disabled"), False)

    def test_no_whole_blank_mark_where_the_portal_offers_none(self):
        with self.assertRaisesRegex(AssertionError, "whole-ballot blank"):
            self.chosen("Ed", encryption="single-contest", whole_blank=True)
        with self.assertRaisesRegex(AssertionError, "whole-ballot blank"):
            self.service._selection(
                "Ed", style("multiple-contests", blank_ballots="disabled"), True
            )


PUBLISHED = {
    "election_id": "e1",
    "election_event_presentation": {"contest_encryption_policy": "multiple-contests"},
    "election_presentation": {
        "blank_ballots_policy": "enabled", "decline_to_vote_policy": "enabled"
    },
    "contests": [{"presentation": {"blank_vote_policy": "warn", "invalid_vote_policy": "allowed",
                                   "allow_writeins": True}}],
}  # fmt: skip


class Admin:
    """Answers the Hasura queries with rows shaped as the release stores them."""

    def __init__(self, results=None):
        self.results = results or {}

    def query(self, query, variables):
        if "results_election" in query:
            return self.results
        if "sequent_backend_ballot_publication(" in query:
            return {"rows": [{"id": "p1"}]}
        if "sequent_backend_ballot_style(" in query:
            other = dict(PUBLISHED, election_id="e2")
            return {"rows": [
                {"election_id": s["election_id"], "area_id": "a1", "ballot_eml": json.dumps(s)}
                for s in (PUBLISHED, other)
            ]}  # fmt: skip
        if "sequent_backend_contest(" in query:
            return {"rows": [{"id": "c1", "election_id": "e1",
                              "presentation": PUBLISHED["contests"][0]["presentation"]}]}  # fmt: skip
        if "cast_vote" in query:
            return {"rows": [{"id": "v1"}, {"id": "v2"}, {"id": "v3"}]}
        if "tally_session_execution" in query:
            return {"rows": [{"results_event_id": "r1"}]}
        raise AssertionError(f"Unexpected query {query}")


def service(results=None):
    service = BallotService()
    stack = service.stack
    stack.admin = Admin(results)
    stack.event = "ev"
    stack.step = lambda *args, **kwargs: (0, "")
    stack.completed = lambda *args: None
    stack.client = types.SimpleNamespace(StepCli=types.SimpleNamespace(last_id=lambda output: "s1"))
    stack.names = {"ca": "A", "cb": "B", "cblank": "Blank vote", "cinvalid": "Invalid vote"}
    service.encryption = "multiple-contests"
    service.election_ids = {"Row 01": "e1"}
    service.rows = {"Row 01": dict(ROW, **{
        "blank votes": "warn", "invalid votes": "allowed", "decline": "enabled"})}  # fmt: skip
    return service


class RealShapes(unittest.TestCase):
    """The readers take what BatteryElection.published_styles and Hasura really return."""

    def test_published_settings_read_from_the_parsed_style(self):
        service().check_published("Row 01")

    def test_published_contest_setting_and_stored_row(self):
        service().check_contest_setting("Row 01", "allow_writeins", "true")
        with self.assertRaises(AssertionError):
            service().check_contest_setting("Row 01", "allow_writeins", "false")

    def test_stored_ballots_match_the_voters_who_cast(self):
        under_test = service()
        under_test.cast_rows = {"Row 01": ["Ada", "Cy", "Ed"]}
        actions = {v: under_test.rows["Row 01"][v] for v in ("Ada", "Bo", "Cy", "Di", "Ed")}
        under_test.check_cast("Row 01", **actions)

    def test_tally_rows_bigints_and_extended_metrics(self):
        results = {
            "elections": [{"election_id": "e1", "blank_ballots": 1}],
            "contests": [{
                "election_id": "e1", "contest_id": "c1", "elegible_census": 5, "total_votes": 4,
                "total_valid_votes": 3, "total_blank_votes": 2, "explicit_blank_votes": 1,
                "implicit_blank_votes": 1, "total_invalid_votes": 1, "explicit_invalid_votes": 1,
                "implicit_invalid_votes": 0,
                "annotations": {"extended_metrics": {"total_declined_to_vote": 1}},
            }],
            "candidates": [
                {"election_id": "e1", "candidate_id": cid, "cast_votes": votes}
                for cid, votes in (("ca", 1), ("cb", 0), ("cblank", 1), ("cinvalid", 1))
            ],
        }  # fmt: skip
        under_test = service(results)
        under_test.tally()
        under_test.check_counts("Row 01", "3", "1", "1", "1")
        under_test.check_candidates("Row 01", **{"A": "1", "B": "0", "Blank vote": "1",
                                                  "Invalid vote": "1"})  # fmt: skip
        under_test.check_ballot_marks("Row 01", "1", "1")
        with self.assertRaises(AssertionError):
            under_test.check_ballot_marks("Row 01", "1", "not reported")


if __name__ == "__main__":
    unittest.main()
