# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Pure checks of BallotService: the event document and the portal-shaped selections."""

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


if __name__ == "__main__":
    unittest.main()
