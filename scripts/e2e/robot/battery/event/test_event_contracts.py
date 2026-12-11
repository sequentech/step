# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The configured events apply cleanly to the release's exported fixture."""

import unittest

from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.common.BatteryElection import BatteryElection
from scripts.e2e.robot.battery.event import EventContracts
from scripts.e2e.robot.battery.event.BallotBuilderRefusals import plain


class ConfiguredEventTests(unittest.TestCase):
    def authored(self, name):
        election = BatteryElection()
        election.new_event(1)
        EventContracts.author(election, EventContracts.authored_events()[name])
        return election

    def test_every_configured_event_applies_to_the_fixture(self):
        for name, owners in EventContracts.authored_events().items():
            with self.subTest(event=name):
                election = self.authored(name)
                for owner, assignments in owners.items():
                    item = election.fixture_item(owner)
                    for path, value in assignments.items():
                        self.assertEqual(settings.read(item, path), value)

    def test_the_event_presentation_is_replaced_not_merged(self):
        presentation = self.authored("D").document["election_event"]["presentation"]
        self.assertEqual(
            sorted(presentation),
            ["i18n", "number_format_policy", "voting_portal_datetime_format"],
        )

    def test_candidate_names_survive_a_replaced_presentation(self):
        election = self.authored("A")
        names = [settings.english_name(c) for c in election.document["candidates"]]
        self.assertEqual(names, ["Alice", "Bob", "Carol"])

    def test_the_audit_link_names_the_exported_event(self):
        election = self.authored("B")
        event = election.document["election_event"]
        self.assertEqual(event["audit_election_event_id"], event["id"])
        self.assertEqual(event["id"], EventContracts.FIXTURE_EVENT_ID)

    def test_the_import_schema_keeps_its_required_event_fields(self):
        for name in EventContracts.authored_events():
            event = self.authored(name).document["election_event"]
            with self.subTest(event=name):
                self.assertIsInstance(event["encryption_protocol"], str)
                self.assertIsInstance(event["is_archived"], bool)



class BallotBuilderReasonTests(unittest.TestCase):
    def test_a_debug_quoted_reason_reads_as_serde_wrote_it(self):
        self.assertEqual(
            plain('Error("invalid type: string \\"robot-x\\", expected a boolean")'),
            'Error("invalid type: string "robot-x", expected a boolean")',
        )

    def test_a_reason_without_quotes_is_unchanged(self):
        self.assertEqual(plain("urls[0]: missing field `url`"), "urls[0]: missing field `url`")


if __name__ == "__main__":
    unittest.main()
