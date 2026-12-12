# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
import unittest

from scripts.e2e.robot.battery.portal import ReviewRules as rules


class PublishRequest(unittest.TestCase):
    def setUp(self):
        self.document = {
            "election_event": {"id": "event"},
            "elections": [{"id": "election", "keys_ceremony_id": None}],
            "contests": [{"id": "contest"}],
            "areas": [{"id": "area"}],
            "candidates": [{"id": "alice"}],
        }

    def test_a_real_key_comes_with_a_synthetic_keys_ceremony(self):
        # OVCS publishes a real key only for an election whose ceremony ran
        # (windmill ballot_styles/ballot_style.rs:135); without the ID encryption refuses it.
        request = rules.publish_request(self.document, "PK", "style")
        self.assertEqual(request["election"]["keys_ceremony_id"], rules.KEYS_CEREMONY_ID)
        self.assertEqual(request["public_key"], "PK")

    def test_the_ceremony_id_is_fixed_and_the_fixture_is_untouched(self):
        first = rules.publish_request(self.document, "PK", "style")
        second = rules.publish_request(self.document, "PK", "style")
        self.assertEqual(first["election"]["keys_ceremony_id"], second["election"]["keys_ceremony_id"])
        self.assertIsNone(self.document["elections"][0]["keys_ceremony_id"])


if __name__ == "__main__":
    unittest.main()
