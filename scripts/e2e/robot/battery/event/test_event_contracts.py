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
        for name, authored in EventContracts.authored_events().items():
            with self.subTest(event=name):
                election = self.authored(name)
                for owner, assignments in EventContracts.owners(authored).items():
                    item = election.fixture_item(owner)
                    for path, value in assignments.items():
                        self.assertEqual(settings.read(item, path), value)

    def test_the_event_presentation_is_replaced_not_merged(self):
        presentation = self.authored("D").document["election_event"]["presentation"]
        self.assertEqual(sorted(presentation), ["i18n", "voting_portal_datetime_format"])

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


class OvcsBundleCheckTests(unittest.TestCase):
    """The configured events must pass OVCS's own check of an import file
    (sequent-core election_config/validate.rs), or every case that reads them fails
    for a reason that is not the setting it reads."""

    # Presentation fields that only release/10.1 declares; OVCS has no reader for them
    # (sequent-core ballot.rs ElectionEventPresentation).
    RELEASE_ONLY = {"favicon_url", "number_format_policy", "page_title", "platform_branding_policy"}
    CHANNELS = ("online", "kiosk", "telephone", "early_voting")  # validate.rs VOTING_CHANNELS

    def authored(self, name):
        election = BatteryElection()
        election.new_event(1)
        EventContracts.author(election, EventContracts.authored_events()[name])
        return election.document

    def test_forensic_storage_uses_a_pseudonymous_event_with_signed_receipts(self):
        # OVCS also enforces the identity restriction when inserting the database row.
        for name in EventContracts.authored_events():
            presentation = self.authored(name)["election_event"]["presentation"]
            if presentation.get("network_data_policy") == "forensic-store":
                with self.subTest(event=name):
                    self.assertEqual(presentation.get("ballot_identity"), "pseudonym")
                    self.assertEqual(presentation["receipts"]["policy"], "signed-by-ballot-box")
                    self.assertIn(presentation["voter_signing_policy"], ("with-credential", "with-signature"))

    def test_every_configured_event_opens_a_way_of_voting(self):
        # validate.rs check_voting_channels: "no way of voting is open" is an error.
        for name in EventContracts.authored_events():
            channels = self.authored(name)["election_event"]["voting_channels"]
            with self.subTest(event=name):
                self.assertTrue(any(channels.get(c) is True for c in self.CHANNELS), channels)

    def test_early_voting_is_open_only_with_an_area_that_allows_it(self):
        # validate.rs check_voting_channels: either half alone is an error.
        for name in EventContracts.authored_events():
            document = self.authored(name)
            early = document["election_event"]["voting_channels"].get("early_voting") is True
            allowing = [a for a in document["areas"]
                        if (a.get("presentation") or {}).get("allow_early_voting") == "allow_early_voting"]
            with self.subTest(event=name):
                self.assertEqual(early, bool(allowing))

    def test_a_candidate_picture_names_its_image_document(self):
        # validate.rs check_images: an image url that does not name image_document_id is an error.
        for name in EventContracts.authored_events():
            for candidate in self.authored(name)["candidates"]:
                document = candidate.get("image_document_id")
                images = [u["url"] for u in (candidate.get("presentation") or {}).get("urls") or []
                          if u.get("is_image") is True]
                if document and images:
                    with self.subTest(event=name, candidate=settings.english_name(candidate)):
                        self.assertIn(document, images[0])

    def test_no_configured_event_authors_a_release_only_setting(self):
        for name, owners in EventContracts.authored_events().items():
            presentation = owners.get("event", {}).get("presentation", {})
            with self.subTest(event=name):
                self.assertFalse(self.RELEASE_ONLY & set(presentation))
                self.assertNotIn("permission_label", owners.get("event", {}))



class BallotBuilderReasonTests(unittest.TestCase):
    def test_a_debug_quoted_reason_reads_as_serde_wrote_it(self):
        self.assertEqual(
            plain('Error("invalid type: string \\"robot-x\\", expected a boolean")'),
            'Error("invalid type: string "robot-x", expected a boolean")',
        )

    def test_a_reason_without_quotes_is_unchanged(self):
        self.assertEqual(plain("urls[0]: missing field `url`"), "urls[0]: missing field `url`")


class TenantLogExportTests(unittest.TestCase):
    """The manifest a SQL export of the tenant log ends with (windmill
    services/audit_log_export.rs sql_footer), written out by hand."""

    FOOTER = (
        "CREATE TABLE audit_log_export (manifest JSONB NOT NULL);\n"
        "INSERT INTO audit_log_export VALUES ('{\"format\":\"SQL\",\"time_zone\":\"Asia/Manila\","
        "\"username\":\"o''brien\",\"entries\":0}'::jsonb);\n"
        "COMMIT;\n"
    )

    def test_the_manifest_is_read_from_the_last_statement(self):
        manifest = EventContracts.sql_export_manifest("BEGIN;\n" + self.FOOTER)
        self.assertEqual(manifest["time_zone"], "Asia/Manila")
        self.assertEqual(manifest["username"], "o'brien")

    def test_an_export_without_a_manifest_is_refused(self):
        with self.assertRaises(AssertionError):
            EventContracts.sql_export_manifest("BEGIN;\nCOMMIT;\n")


class CensusDigestTests(unittest.TestCase):
    def test_the_digest_is_the_lower_case_sha256_of_the_file(self):
        import tempfile
        from pathlib import Path

        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "census.csv"
            path.write_bytes(b"abc")
            self.assertEqual(
                EventContracts.file_sha256(path),
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            )


class TallyResultsDatabaseTests(unittest.TestCase):
    def test_json_text_columns_are_read_as_json(self):
        row = {"labels": '{"team": "north"}', "presentation": '{"urls": [{"url": "u", "is_image": true}]}'}
        self.assertEqual(EventContracts.results_database_value(row, "labels"), {"team": "north"})
        self.assertEqual(EventContracts.results_database_value(row, "presentation.urls"), [{"url": "u", "is_image": True}])

    def test_flags_stored_as_numbers_or_text_compare_as_booleans(self):
        self.assertIs(EventContracts.results_database_value({"is_audit": 0}, "is_audit", False), False)
        self.assertIs(EventContracts.results_database_value({"is_public": "true"}, "is_public", True), True)

    def test_plain_text_stays_text(self):
        self.assertEqual(EventContracts.results_database_value({"description": "Robot"}, "description"), "Robot")

    def test_the_tallied_configured_event_is_marked_and_not_an_owner(self):
        authored = EventContracts.authored_events()["T"]
        self.assertIs(authored.get("tally"), True)
        self.assertEqual(EventContracts.owners(authored).keys() & {"tally"}, set())


if __name__ == "__main__":
    unittest.main()
