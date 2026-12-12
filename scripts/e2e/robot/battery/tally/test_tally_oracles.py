# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The independent oracles and census rows of the tally stack cases."""

import base64
import json
import hashlib
import unittest

from scripts.e2e.robot.battery.tally import tally_oracles as oracles


class CensusRowsTests(unittest.TestCase):
    VOTERS = [("North", ["Alice"]), ("North", ["Bob"]), ("South", ["Carol", "Bob"])]

    def test_rows_place_each_voter_in_their_area_without_a_weight_column(self):
        header, rows = oracles.census_rows("t1", self.VOTERS, "mayor", weights=None)
        self.assertEqual(
            header,
            ["username", "area_name", "email", "email_verified", "password",
             "authorized-election-ids"],
        )  # fmt: skip
        self.assertEqual([row[0] for row in rows], ["e2e-t1-a1", "e2e-t1-a2", "e2e-t1-a3"])
        self.assertEqual([row[1] for row in rows], ["North", "North", "South"])
        self.assertEqual(rows[0][2], "e2e-t1-a1@example.invalid")
        self.assertEqual({row[5] for row in rows}, {"mayor"})

    def test_vote_weights_add_the_vote_weight_column_with_one_for_unweighted_areas(self):
        header, rows = oracles.census_rows("t1", self.VOTERS, "mayor", weights={"North": 3})
        self.assertEqual(header[-1], "vote-weight")
        self.assertEqual([row[-1] for row in rows], ["3", "3", "1"])

    def test_a_weight_below_one_is_refused_before_import(self):
        with self.assertRaises(ValueError):
            oracles.census_rows("t1", self.VOTERS, "mayor", weights={"North": 0})


class BallotBoxKeyTests(unittest.TestCase):
    RAW = bytes(range(32))

    def test_key_id_is_the_first_eight_bytes_of_the_sha256_of_the_ed25519_spki(self):
        public_key = base64.b64encode(self.RAW).decode()
        spki = bytes.fromhex("302a300506032b6570032100") + self.RAW
        self.assertEqual(len(spki), 44)
        self.assertEqual(
            oracles.ballot_box_key_id(public_key), hashlib.sha256(spki).digest()[:8].hex()
        )

    def test_a_public_key_that_is_not_32_bytes_is_rejected(self):
        with self.assertRaises(AssertionError):
            oracles.ballot_box_key_id(base64.b64encode(b"short").decode())

    def test_a_published_key_whose_id_does_not_match_is_rejected(self):
        public_key = base64.b64encode(self.RAW).decode()
        good = oracles.ballot_box_key_id(public_key)
        oracles.check_ballot_box_key({"key_id": good, "public_key": public_key})
        with self.assertRaises(AssertionError):
            oracles.check_ballot_box_key({"key_id": "00" * 8, "public_key": public_key})
        with self.assertRaises(AssertionError):
            oracles.check_ballot_box_key(None)


class BatchAnonymityTests(unittest.TestCase):
    def test_an_area_below_five_voters_is_refused_with_its_own_count(self):
        self.assertEqual(oracles.MIN_BATCH_VOTERS, 5)
        expected = oracles.batch_anonymity_refusal(4)
        self.assertIn("under the refuse batch anonymity policy", expected[0])
        self.assertEqual(expected[1], "batch offset 0 holds the ballots of 4 voter(s), fewer than 5")

    def test_five_voters_or_none_are_never_a_refusal(self):
        for voters in (0, 5, 9):
            with self.assertRaises(ValueError):
                oracles.batch_anonymity_refusal(voters)

    def test_refusal_found_only_in_a_log_naming_the_area(self):
        texts = oracles.batch_anonymity_refusal(4)
        log = (
            "Refusing to extract the ballots of election E area NORTH under the refuse batch "
            "anonymity policy: batch offset 0 holds the ballots of 4 voter(s), fewer than 5"
        )
        self.assertTrue(oracles.log_refuses_area([{"log_text": log}], "NORTH", texts))
        self.assertFalse(oracles.log_refuses_area([{"log_text": log}], "SOUTH", texts))
        self.assertFalse(oracles.log_refuses_area([{"log_text": "Tally started"}], "NORTH", texts))


class ImportCsvTests(unittest.TestCase):
    def test_a_count_of_unblank_valid_ballots_writes_every_required_field(self):
        text = oracles.import_csv("PAPER", "North", "mayor", {"alice": 4, "bob": 2}, 2)
        lines = text.splitlines()
        self.assertEqual(
            lines[0], "channel,area_name,contest_external_id,field,candidate_external_id,value"
        )
        self.assertEqual(
            sorted(lines[1:]),
            sorted([
                "PAPER,North,mayor,candidate_votes,alice,4",
                "PAPER,North,mayor,candidate_votes,bob,2",
                "PAPER,North,mayor,total_blank_votes,,0",
                "PAPER,North,mayor,implicit_invalid,,0",
                "PAPER,North,mayor,explicit_invalid,,0",
                "PAPER,North,mayor,total_valid_votes,,2",
                "PAPER,North,mayor,total_votes,,2",
                "PAPER,North,mayor,census,,2",
            ]),
        )

    def test_a_count_without_ballots_or_with_an_unknown_channel_is_refused(self):
        with self.assertRaises(ValueError):
            oracles.import_csv("PAPER", "North", "mayor", {"alice": 1}, 0)
        with self.assertRaises(ValueError):
            oracles.import_csv("ONLINE", "North", "mayor", {"alice": 1}, 1)

    def test_the_preview_json_is_read_after_step_cli_success_line(self):
        output = 'noise\n\x1b[32mSuccess! Tally sheet import preview:\x1b[0m\n{\n  "items": []\n}\n'
        self.assertEqual(oracles.preview_from_output(output), {"items": []})
        with self.assertRaises(AssertionError):
            oracles.preview_from_output("Error! Failed to preview tally sheet import: x\n")


class DelegationTests(unittest.TestCase):
    def test_a_delegator_is_in_the_census_and_does_not_cast_a_second_vote(self):
        from unittest.mock import Mock
        from scripts.e2e.robot.battery.tally.TallyStack import TallyStack

        stack = TallyStack()
        stack.voters_prefer("North", "Alice")
        stack.add_delegator("North", "1")
        stack.voters_prefer("South", "Bob")
        stack.stored = Mock(return_value="plurality-at-large")
        stack._cast_ranked = Mock()
        stack.cast_preferences()
        self.assertEqual(stack.electorate, 3)
        self.assertEqual(stack.delegations, {2: 1})
        self.assertEqual([call.args for call in stack._cast_ranked.call_args_list], [(1, ["Alice"]), (3, ["Bob"])])

    VOTERS = [("North", ["Alice"]), ("North", ["Bob"]), ("North", None), ("South", ["Carol"])]

    def test_a_delegator_names_its_delegate_and_other_rows_leave_the_column_empty(self):
        header, rows = oracles.census_rows("t1", self.VOTERS, "mayor", delegations={3: 2})
        self.assertEqual(header[-1], "delegate-vote-to")
        self.assertEqual([row[-1] for row in rows], ["", "", "e2e-t1-a2", ""])

    def test_a_delegation_to_oneself_across_areas_or_beyond_the_census_is_refused(self):
        for delegations in ({3: 3}, {3: 4}, {3: 9}):
            with self.assertRaises(ValueError):
                oracles.census_rows("t1", self.VOTERS, "mayor", delegations=delegations)

    def test_weights_and_delegations_give_both_columns_in_that_order(self):
        header, rows = oracles.census_rows("t1", self.VOTERS, "mayor", {"North": 2}, {3: 1})
        self.assertEqual(header[-2:], ["vote-weight", "delegate-vote-to"])
        self.assertEqual(rows[2][-2:], ["2", "e2e-t1-a1"])

    def test_the_realm_profile_declares_an_attribute_once_for_administrators_only(self):
        profile = {"attributes": [{"name": "area-id"}]}
        realm = {"components": {oracles.USER_PROFILE_PROVIDER: [
            {"config": {oracles.USER_PROFILE_CONFIG: [json.dumps(profile)]}}]}}
        oracles.declare_profile_attribute(realm, "delegate-vote-to")
        oracles.declare_profile_attribute(realm, "delegate-vote-to")
        (component,) = realm["components"][oracles.USER_PROFILE_PROVIDER]
        stored = json.loads(component["config"][oracles.USER_PROFILE_CONFIG][0])
        names = [a["name"] for a in stored["attributes"]]
        self.assertEqual(names, ["area-id", "delegate-vote-to"])
        self.assertEqual(stored["attributes"][1]["permissions"], {"view": ["admin"], "edit": ["admin"]})

    def test_a_realm_without_a_user_profile_is_refused(self):
        with self.assertRaises(AssertionError):
            oracles.declare_profile_attribute({"components": {}}, "delegate-vote-to")


class IssuerKeyFileTests(unittest.TestCase):
    RAW = bytes(range(32))

    def test_a_key_file_in_hex_base64_or_pem_gives_the_raw_key(self):
        spki = bytes.fromhex("302a300506032b6570032100") + self.RAW
        pem = "-----BEGIN PUBLIC KEY-----\n" + base64.b64encode(spki).decode() + "\n-----END PUBLIC KEY-----\n"
        for text in (self.RAW.hex() + "\n", base64.b64encode(self.RAW).decode(), pem):
            self.assertEqual(oracles.raw_ed25519_key(text), self.RAW)

    def test_a_key_file_of_another_length_is_refused(self):
        with self.assertRaises(AssertionError):
            oracles.raw_ed25519_key("00ff")


class StepCliJsonTests(unittest.TestCase):
    def test_the_json_after_a_named_success_line_is_read(self):
        output = "Success! Created tally sheet import:\n{\"id\": \"i1\"}\n"
        self.assertEqual(oracles.json_after(output, "Success! Created tally sheet import:"), {"id": "i1"})
        with self.assertRaises(AssertionError):
            oracles.json_after(output, "Success! Tally sheet import preview:")


if __name__ == "__main__":
    unittest.main()
