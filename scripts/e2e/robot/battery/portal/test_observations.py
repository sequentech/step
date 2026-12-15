# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Checks of the browser lane's text parsing, with inputs shaped like the OVCS portal's."""

import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from scripts.e2e.robot.battery.portal import audit_tool
from scripts.e2e.robot.battery.portal import observations as seen

ALICE, BOB = "a1b2c3d4-0000-4000-8000-000000000001", "a1b2c3d4-0000-4000-8000-000000000002"


class BallotId(unittest.TestCase):
    def test_review_text_from_the_english_translation(self):
        # ui-core translations: ballotHash "Your Ballot ID: {{ballotId}}"
        self.assertEqual(seen.ballot_id("Your Ballot ID: 0f3a9c00d1e2b3a4"), "0f3a9c00d1e2b3a4")

    def test_bare_receipt_value(self):
        self.assertEqual(seen.ballot_id("  0F3A9C00D1E2B3A4\n"), "0f3a9c00d1e2b3a4")

    def test_text_without_an_id_is_an_error(self):
        with self.assertRaises(AssertionError):
            seen.ballot_id("Your Ballot ID: ")

    def test_the_ballot_boxs_short_id(self):
        # ui-core services/ballotId.ts: Crockford base32, two groups of four (FTBE-MHRX).
        self.assertEqual(seen.ballot_id("Your Ballot ID: FTBE-MHRX"), "FTBE-MHRX")
        self.assertEqual(seen.ballot_id(" ftbe-mhrx "), "FTBE-MHRX")

    def test_a_short_id_outside_the_alphabet_is_not_one(self):
        with self.assertRaises(AssertionError):
            seen.ballot_id("Your Ballot ID: FTBU-MHRX")

    def test_short_and_long_ids_are_told_apart(self):
        self.assertEqual(seen.ballot_id_kind("FTBE-MHRX"), "ballot box")
        self.assertEqual(seen.ballot_id_kind("0f3a9c00d1e2b3a4"), "ballot hash")

    def test_two_ids_are_an_error(self):
        with self.assertRaises(AssertionError):
            seen.ballot_id("0f3a9c00d1e2b3a4 0f3a9c00d1e2b3a5")


class Dialogs(unittest.TestCase):
    def test_unfilled_entry_uses_the_count_text(self):
        # en.ts: unfilledContestsDialog.selected "{{selected}} of {{max}} selected"
        self.assertEqual(
            seen.unfilled_entry(" Council seats ", "1 of 2 selected"), "Council seats 1 of 2"
        )

    def test_unfilled_entry_with_nothing_selected(self):
        self.assertEqual(
            seen.unfilled_entry("Council seats", "0 of 2 selected · No vote for this office"),
            "Council seats 0 of 2",
        )

    def test_unfilled_entry_without_a_count_is_an_error(self):
        with self.assertRaises(AssertionError):
            seen.unfilled_entry("Council seats", "selected")

    def test_cast_dialog_names(self):
        self.assertEqual(seen.cast_dialog("none"), "none")
        self.assertEqual(seen.cast_dialog("confirm"), "the cast confirmation")
        self.assertEqual(
            seen.cast_dialog("unfilled", ["Council seats 1 of 2"]),
            "unfilled positions: Council seats 1 of 2",
        )

    def test_audit_placement(self):
        self.assertEqual(seen.audit_placement(True, False), "action-row")
        self.assertEqual(seen.audit_placement(False, True), "help-dialog")
        self.assertEqual(seen.audit_placement(False, False), "absent")
        self.assertEqual(seen.audit_placement(True, True), "both")


class CaptureGuard(unittest.TestCase):
    KEYCLOAK = "http://keycloak:8090/"
    PORTAL = "http://localhost:3000/tenant/t/event/e"

    def refusal(self, url, password_fields=0):
        return seen.capture_refusal(url, self.KEYCLOAK, password_fields)

    def test_portal_screens_may_be_captured(self):
        self.assertIsNone(self.refusal(f"{self.PORTAL}/election-chooser?lang=en"))
        self.assertIsNone(self.refusal(f"{self.PORTAL}/election/x/audit"))

    def test_keycloak_pages_are_refused(self):
        login = "http://keycloak:8090/realms/tenant-t-event-e/login-actions/authenticate"
        self.assertEqual(self.refusal(login), "the page is served by Keycloak")

    def test_realm_paths_on_another_host_are_refused(self):
        self.assertEqual(
            self.refusal("http://localhost:3000/realms/x/protocol/openid-connect/auth"),
            "the page is a Keycloak realm page",
        )

    def test_a_password_field_is_refused(self):
        self.assertEqual(
            self.refusal(f"{self.PORTAL}/login", password_fields=1),
            "a password field is on the page",
        )

    def test_oauth_parameters_in_the_address_are_refused(self):
        for suffix in ("/login#state=s&code=c", "/login?session_state=x", "#access_token=t"):
            self.assertEqual(
                self.refusal(self.PORTAL + suffix), "the address carries authentication parameters"
            )

    def test_the_reason_never_repeats_the_address(self):
        reason = self.refusal(self.PORTAL + "/login#code=SECRETCODE")
        self.assertNotIn("SECRETCODE", reason)

    def test_non_web_pages_are_refused(self):
        self.assertEqual(self.refusal("about:blank"), "the page is not a portal page")


class Launch(unittest.TestCase):
    def test_headless_bundled_chromium(self):
        self.assertEqual(seen.launch_options(), {"headless": True})


class Meaning(unittest.TestCase):
    def contest(self, **changes):
        contest = {
            "contest_id": "k",
            "selected_candidate_ids": [ALICE],
            "ranks": {ALICE: 0},
            "write_ins": {},
            "is_explicit_invalid": False,
            "is_decline_to_vote": False,
            "is_blank_ballot": False,
            "invalid_errors": [],
            "invalid_alerts": ["errors.implicit.underVote"],
        }
        contest.update(changes)
        return contest

    def test_names_replace_candidate_ids(self):
        self.assertEqual(
            seen.decoded_meaning([self.contest()], {ALICE: "Alice", BOB: "Bob"}),
            [{"selected": ["Alice"], "ranks": {"Alice": 0}, "flags": [], "errors": []}],
        )

    def test_flags_are_named(self):
        meaning = seen.decoded_meaning(
            [self.contest(is_blank_ballot=True, is_explicit_invalid=True)], {ALICE: "Alice"}
        )
        self.assertEqual(meaning[0]["flags"], ["blank", "explicitly invalid"])


class Tool(unittest.TestCase):
    def test_missing_tool_is_reported(self):
        with tempfile.TemporaryDirectory() as empty, mock.patch.dict(
            os.environ, {"STEP_BALLOT_AUDIT_BIN": "", "STEP_E2E_BIN_DIR": empty}
        ), mock.patch.object(audit_tool, "ROOT", Path(empty)):
            with self.assertRaises(AssertionError):
                audit_tool.binary()

    def test_failed_command_raises_with_the_tool_error(self):
        with tempfile.TemporaryDirectory() as directory:
            tool = Path(directory) / "tool"
            tool.write_text(
                "#!/bin/sh\n"
                'printf \'{"ok":false,"error":"Unknown command"}\' > "$5"\n'
                "exit 1\n"
            )
            tool.chmod(0o755)
            with mock.patch.dict(os.environ, {"STEP_BALLOT_AUDIT_BIN": str(tool)}):
                with self.assertRaisesRegex(AssertionError, "Unknown command"):
                    audit_tool.run("nothing", {}, directory)


class MarkedChoice(unittest.TestCase):
    def test_exactly_the_wanted_names_are_marked(self):
        seen.require_marked(["Alice", "Bob"], ["Alice"], {"Alice"})

    def test_a_wanted_name_not_on_the_ballot_fails(self):
        with self.assertRaises(AssertionError):
            seen.require_marked(["ALICE", "Bob"], [], {"Alice"})

    def test_a_wrong_or_missing_mark_fails(self):
        for checked in ([], ["Bob"], ["Alice", "Bob"]):
            with self.assertRaises(AssertionError):
                seen.require_marked(["Alice", "Bob"], checked, {"Alice"})


class PortalText(unittest.TestCase):
    """P8: each product's English wording of the texts the stories quote from OVCS."""

    def test_ovcs_reads_the_quoted_text(self):
        self.assertEqual(seen.portal_text('a refusal "Your vote is invalid or blank"', "ovcs"),
                         'a refusal "Your vote is invalid or blank"')

    def test_release_reads_its_own_wording(self):
        self.assertEqual(seen.portal_text('a warning "Your vote is invalid or blank" the voter may continue past',
                                          "release-10.1"),
                         'a warning "Invalid or blank vote" the voter may continue past')
        self.assertEqual(seen.portal_text("This selection will be counted as an invalid vote", "release-10.1"),
                         "Selection marked will be considered invalid vote.")
        self.assertEqual(seen.portal_text('a warning "Review your ballot"', "release-10.1"), 'a warning "Review your ballot"')

    def test_the_product_under_test_is_the_default(self):
        with mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "release-10.1"}):
            self.assertEqual(seen.portal_text("Your vote is invalid or blank"), "Invalid or blank vote")
        with mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "ovcs"}):
            self.assertEqual(seen.portal_text("Your vote is invalid or blank"), "Your vote is invalid or blank")

    def test_each_wording_is_in_the_checkouts_translations(self):
        # On an OVCS checkout the quoted texts are its English translations; on a release 10.1
        # checkout the mapped texts are.
        from scripts.e2e.robot.battery.common import product

        checkout = product.FILE.read_text().strip()
        root = Path(__file__).resolve().parents[5]
        english = "".join(
            path.read_text() for path in (root / "packages/voting-portal/src/translations/en.ts",
                                          root / "packages/ui-core/src/translations/en.ts") if path.is_file()
        )
        for quoted, own in seen.PORTAL_TEXTS["release-10.1"].items():
            self.assertIn(f'"{quoted if checkout == "ovcs" else own}"', english)


if __name__ == "__main__":
    unittest.main()
