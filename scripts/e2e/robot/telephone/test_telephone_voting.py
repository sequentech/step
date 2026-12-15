# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The opt-in telephone suite's own logic: opting in, the census and the keys of one call."""

import csv
import io
import unittest

from scripts.e2e.robot.telephone import TelephoneVoting as telephone

SECRETS = {
    "KEYCLOAK_IVR_SERVICE_CLIENT_SECRET": "service",
    "KEYCLOAK_IVR_VOTING_CLIENT_SECRET": "voting",
}


class OptInTests(unittest.TestCase):
    def test_without_the_simulator_the_case_is_skipped_with_its_reason(self):
        reason = telephone.missing_inputs({**SECRETS})
        self.assertIn("STEP_ROBOT_IVR_CLI", reason)

    def test_without_the_ivr_client_secrets_the_case_is_skipped_naming_them(self):
        reason = telephone.missing_inputs({"STEP_ROBOT_IVR_CLI": "/opt/ivr-cli"})
        self.assertIn("KEYCLOAK_IVR_SERVICE_CLIENT_SECRET", reason)
        self.assertIn("KEYCLOAK_IVR_VOTING_CLIENT_SECRET", reason)

    def test_an_empty_value_is_not_an_opt_in(self):
        self.assertTrue(telephone.missing_inputs({**SECRETS, "STEP_ROBOT_IVR_CLI": " "}))

    def test_with_every_input_nothing_is_missing(self):
        self.assertEqual(telephone.missing_inputs({**SECRETS, "STEP_ROBOT_IVR_CLI": "/opt/ivr-cli"}), "")


class CensusTests(unittest.TestCase):
    def test_telephone_voters_have_numeric_usernames_pins_and_distinct_birth_dates(self):
        voters = telephone.telephone_voters(3)
        self.assertEqual([v["username"] for v in voters], ["9001", "9002", "9003"])
        self.assertEqual([v["password"] for v in voters], ["4801", "4802", "4803"])
        self.assertEqual([v["dateOfBirth"] for v in voters], ["1970-01-01", "1970-01-02", "1970-01-03"])

    def test_the_census_file_has_the_columns_import_voters_and_the_public_driver_read(self):
        text = telephone.census_csv(telephone.telephone_voters(1), "Area", "e1|e2")
        rows = list(csv.DictReader(io.StringIO(text)))
        self.assertEqual(rows, [{
            "username": "9001", "area_name": "Area", "email": "9001@example.invalid",
            "email_verified": "true", "password": "4801", "dateOfBirth": "1970-01-01",
            "authorized-election-ids": "e1|e2",
        }])  # fmt: skip

    def test_more_voters_than_the_fixed_birth_dates_are_refused(self):
        with self.assertRaises(ValueError):
            telephone.telephone_voters(32)


class KeysTests(unittest.TestCase):
    def test_candidates_are_numbered_in_alphabetical_order_from_one(self):
        names = ["Carol", "Alice", "Bob"]
        self.assertEqual([telephone.candidate_key(n, names) for n in ("Alice", "Bob", "Carol")], ["1", "2", "3"])

    def test_an_unknown_candidate_is_refused(self):
        with self.assertRaises(ValueError):
            telephone.candidate_key("Dave", ["Alice", "Bob"])

    def test_one_call_keys_the_documented_steps_with_the_choice_in_the_contest(self):
        keys = [line for line in telephone.call_script("2").splitlines() if line and not line.startswith("//")]
        self.assertEqual(keys, ["1", "{{DOB}}", "{{PIN}}", "2", "1", "1", "2", "1", "0", "1"])

    def test_the_script_keeps_the_placeholders_the_public_driver_fills(self):
        script = telephone.call_script("1")
        self.assertIn("{{DOB}}", script)
        self.assertIn("{{PIN}}", script)


class StoredChannelTests(unittest.TestCase):
    def test_each_counted_voter_reads_as_one_channel(self):
        self.assertEqual(telephone.stored_channels({"TELEPHONE": 2, "ONLINE": 1, "KIOSK": 0}),
                         ["ONLINE", "TELEPHONE", "TELEPHONE"])

    def test_no_voter_reads_as_no_channel(self):
        self.assertEqual(telephone.stored_channels({}), [])

    def test_a_ballot_without_a_channel_reads_as_none(self):
        self.assertEqual(telephone.stored_channels({"TELEPHONE": 1, None: 1}), ["None", "TELEPHONE"])


if __name__ == "__main__":
    unittest.main()
