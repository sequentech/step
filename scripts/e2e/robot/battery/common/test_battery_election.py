# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline tests of the product adapters under the shared battery keywords and journeys clients.

python3 -m unittest scripts.e2e.robot.battery.common.test_battery_election
"""

import csv
import importlib
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from scripts.e2e.journeys import fixtures

SYNTHETIC_ENV = {
    "SUPER_ADMIN_TENANT_ID": "tenant",
    "HASURA_ENDPOINT": "http://hasura.invalid/v1/graphql",
    "KEYCLOAK_URL": "http://keycloak.invalid",
    "AWS_S3_PRIVATE_URI": "http://minio.invalid",
    "AWS_S3_PUBLIC_BUCKET": "public",
    "AWS_S3_JWKS_CERTS_PATH": "certs.json",
    "ADMIN_USERNAME": "admin",
    "ADMIN_PASSWORD": "synthetic-admin-password",
    "API_KEY_CLIENT_SECRET": "synthetic-api-client-secret",
}


def on_product(case, name):
    """Run one test as product `name`, whatever STEP_E2E_PRODUCT the run has."""
    patcher = mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": name})
    patcher.start()
    case.addCleanup(patcher.stop)


def token(sub):
    """An unsigned JWT whose payload names `sub`, as BatteryElection decodes it."""
    import base64

    payload = base64.urlsafe_b64encode(json.dumps({"sub": sub}).encode()).decode().rstrip("=")
    return f"header.{payload}.signature"


def runtime_modules():
    """client, bootstrap and voting read their endpoints on import; give them synthetic ones."""
    patcher = mock.patch.dict(os.environ, SYNTHETIC_ENV)
    patcher.start()
    from scripts.e2e.journeys import bootstrap, client, voting

    return patcher, client, bootstrap, voting


class FixtureFormsTests(unittest.TestCase):
    def test_robot_uses_one_council_and_journeys_keep_their_elections(self):
        council = fixtures.council_event("http://localhost:3000", "t")
        self.assertEqual([fixtures.display_name(e) for e in council["elections"]], ["City council"])
        self.assertEqual([a["name"] for a in council["areas"]], [fixtures.AREA_NAME])
        journeys = fixtures.election_event(
            "http://localhost:3000", "t", area_specs=(fixtures.AREA["A"],)
        )
        self.assertEqual([a["name"] for a in journeys["areas"]], ["E2E area A"])
        standard = fixtures.election_event("http://localhost:3000", "t")
        self.assertEqual(len(standard["elections"]), 2)
        self.assertEqual(len(standard["areas"]), len(fixtures.AREAS))

    def test_only_the_ovcs_journeys_event_says_it_does_not_seal(self):
        # Release 10.1 has no ballot box seals, so its event carries no seal policy.
        for name, policy in (("ovcs", "do-not-seal"), ("release-10.1", None)):
            with mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": name}):
                event = fixtures.election_event("http://localhost:3000", "t")
            self.assertEqual(event["election_event"]["presentation"].get("ballot_box_seal_policy"), policy)

    def test_both_census_forms_write_the_platform_columns(self):
        with tempfile.TemporaryDirectory() as directory:
            council = Path(directory) / "council.csv"
            names = fixtures.write_census(council, "t", 2, "council-t")
            journeys = Path(directory) / "journeys.csv"
            voters = fixtures.census("t", {"B": 1})
            self.assertIsNone(fixtures.write_census(journeys, voters, {"B": "main"}))
            with council.open() as one, journeys.open() as two:
                council_rows, journeys_rows = list(csv.DictReader(one)), list(csv.DictReader(two))
        self.assertEqual(names, ["e2e-t-a1", "e2e-t-a2"])
        self.assertEqual({r["area_name"] for r in council_rows}, {fixtures.AREA_NAME})
        self.assertEqual(
            [(r["username"], r["area_name"], r["authorized-election-ids"]) for r in journeys_rows],
            [("e2e-t-b1", "E2E area B", "main")],
        )
        with self.assertRaises(TypeError):
            fixtures.write_census(journeys, voters, {"B": "main"}, "extra")


class StoredBallotTests(unittest.TestCase):
    def setUp(self):
        from scripts.e2e.robot.battery.common import BatteryElection as module

        self.module = module

    def test_only_accepted_ballots_and_the_id_source_is_named(self):
        votes = [
            {"election_id": "e1", "area_id": "a", "ballot_id": "box-id", "status": "valid"},
            {"election_id": "e1", "area_id": "a", "ballot_id": None, "status": "pending"},
            {"election_id": "e2", "area_id": "a", "ballot_id": None, "status": "valid"},
            {"election_id": "e2", "area_id": "a", "ballot_id": None, "status": "valid"},
        ]
        rows = self.module.stored_rows(3, votes, ["receipt-1", "receipt-2"])
        self.assertEqual(
            [(r["ballot_id"], r["ballot_id_source"], r["election_id"], r["voter"]) for r in rows],
            [("box-id", "box", "e1", 3), ("receipt-2", "receipt", "e2", 3), (None, "hidden", "e2", 3)],
        )
        self.assertTrue(all("voting_channel" not in row for row in rows))

    def test_the_channel_check_compares_stored_voters_with_the_statistics(self):
        on_product(self, "ovcs")
        library = self.module.BatteryElection()
        library.elections = [{"id": "e1"}]
        stored = [{"voter": 1, "election_id": "e1"}, {"voter": 1, "election_id": "e1"},
                  {"voter": 2, "election_id": "e1"}]  # fmt: skip
        library.ballot_box_ballots = lambda election: stored
        library.voters_by_channel = lambda election: {"ONLINE": 2}
        library.check_stored_channels("ONLINE")
        library.voters_by_channel = lambda election: {"ONLINE": 1, "KIOSK": 1}
        with self.assertRaisesRegex(AssertionError, "Voters per voting channel"):
            library.check_stored_channels("ONLINE")
        library.ballot_box_ballots = lambda election: []
        with self.assertRaisesRegex(AssertionError, "no stored ballot"):
            library.check_stored_channels("ONLINE")


class ReleaseStoredBallotTests(unittest.TestCase):
    """Release 10.1 reads the administrator's sequent_backend_cast_vote rows (P1, P9)."""

    ROWS = [
        {"ballot_id": "b1", "status": "valid", "election_id": "e1", "area_id": "a", "voter_id_string": "u1",
         "annotations": {"voting_channel": "ONLINE"}, "created_at": "2026-01-01T00:00:01"},
        {"ballot_id": "b2", "status": "valid", "election_id": "e1", "area_id": "a", "voter_id_string": "u2",
         "annotations": {"voting_channel": "ONLINE"}, "created_at": "2026-01-01T00:00:02"},
        {"ballot_id": "b3", "status": "valid", "election_id": "e1", "area_id": "a", "voter_id_string": "u2",
         "annotations": {"voting_channel": "KIOSK"}, "created_at": "2026-01-01T00:00:03"},
        {"ballot_id": "b4", "status": "pending", "election_id": "e1", "area_id": "a", "voter_id_string": "u1",
         "annotations": {"voting_channel": "TELEPHONE"}, "created_at": "2026-01-01T00:00:04"},
        {"ballot_id": "b5", "status": "valid", "election_id": "e1", "area_id": "a", "voter_id_string": "stranger",
         "annotations": {"voting_channel": "ONLINE"}, "created_at": "2026-01-01T00:00:05"},
    ]  # fmt: skip

    def setUp(self):
        on_product(self, "release-10.1")
        from scripts.e2e.robot.battery.common import BatteryElection as module

        self.library = module.BatteryElection()
        self.library._runtime = lambda: None
        self.library.event = "event"
        self.library.elections = [{"id": "e1"}]
        self.library.voters = ["e2e-a1", "e2e-a2"]
        self.library.tokens = {1: token("u1"), 2: token("u2")}
        self.library.admin = mock.Mock()
        self.library.admin.query.return_value = {"rows": self.ROWS}

    def test_stored_ballots_are_the_census_voters_accepted_rows(self):
        rows = self.library.stored_ballots()
        self.assertEqual([(r["ballot_id"], r["ballot_id_source"], r["voter"]) for r in rows],
                         [("b1", "box", 1), ("b2", "box", 2), ("b3", "box", 2)])  # fmt: skip
        query = self.library.admin.query.call_args.args[0]
        self.assertIn("sequent_backend_cast_vote", query)

    def test_voters_count_on_the_channel_of_their_latest_accepted_ballot(self):
        self.assertEqual(self.library.voters_by_channel("e1"), {"ONLINE": 2, "KIOSK": 1})

    def test_the_channel_check_reads_every_row_of_the_election(self):
        self.library.admin.query.return_value = {"rows": self.ROWS[:2]}
        self.library.check_stored_channels("ONLINE")
        self.library.admin.query.return_value = {"rows": self.ROWS[:3]}
        with self.assertRaisesRegex(AssertionError, "Voting channel of the stored ballots"):
            self.library.check_stored_channels("ONLINE")

    def test_ovcs_has_no_administrator_cast_votes(self):
        on_product(self, "ovcs")
        with self.assertRaisesRegex(AssertionError, "OVCS has no sequent_backend_cast_vote"):
            self.library.admin_cast_votes()

    def test_release_keeps_one_area_for_early_voting(self):
        self.library.document = {"areas": [{"id": "a"}], "area_contests": [{"id": "l"}]}
        self.library.add_early_voting_area()
        self.assertEqual(len(self.library.document["areas"]), 1)


class FailedImportCauseTests(unittest.TestCase):
    """`the failed import task should give the cause`: OVCS checks it, release 10.1 has none (P4)."""

    def library(self, code="import-refused"):
        from scripts.e2e.robot.battery.common import BatteryElection as module

        library = module.BatteryElection()
        library.last_outcome = module.Outcome("Import", False, code, "message")
        library.import_refusal_reports = mock.Mock()
        return library

    def test_ovcs_reads_the_cause_of_the_failed_step(self):
        on_product(self, "ovcs")
        library = self.library()
        library.failed_import_task_cause("unknown variant `sometimes`")
        library.import_refusal_reports.assert_called_once_with("unknown variant `sometimes`")

    def test_release_has_no_cause_to_read_but_needs_a_refused_import(self):
        on_product(self, "release-10.1")
        library = self.library()
        library.failed_import_task_cause("unknown variant `sometimes`")
        library.import_refusal_reports.assert_not_called()
        with self.assertRaises(AssertionError):
            self.library(code="").failed_import_task_cause("unknown variant `sometimes`")


class ImportRefusalTests(unittest.TestCase):
    def refused(self, text):
        """Whether `step-robot scan-artifacts` refuses to publish text with the OVCS signer database password."""
        import subprocess

        root = Path(__file__).resolve().parents[5]
        robot = Path(os.environ.get("STEP_E2E_STEP_ROBOT") or root / "packages/target/debug/step-robot")
        if not robot.is_file():
            self.skipTest(f"step-robot is not built at {robot}: cargo build --locked -p step-robot in packages/")
        with tempfile.TemporaryDirectory() as directory:
            Path(directory, "output.txt").write_text(text)
            environment = {"PATH": os.environ.get("PATH", ""), "ELECTORAL_LOG_PG_PASSWORD": "electoral_log"}
            scan = subprocess.run([str(robot), "scan-artifacts", directory], env=environment,
                                  capture_output=True, text=True, check=False)  # fmt: skip
        self.assertIn(scan.returncode, (0, 1), scan.stderr)
        return scan.returncode == 1

    def test_only_the_complete_matched_reason_is_logged(self):
        from scripts.e2e.robot.battery.common import BatteryElection as module

        reason = "'robot-signer' is not a valid electoral_log_signer_policy"
        # The last copy of the field used to be clipped at character 500.
        reply = (reason + " ").ljust(474, "x") + " electoral_log_signer_policy"
        self.assertTrue(self.refused(reply[:500]))
        election = module.BatteryElection()
        election.last_outcome = module.Outcome("Import", False, "import-refused", reply)
        with mock.patch.object(module.logger, "info") as log:
            election.import_refusal_reports(reason)
            with self.assertRaisesRegex(AssertionError, "does not report") as mismatch:
                election.import_refusal_reports("a different refusal")
        self.assertIn(reason, str(mismatch.exception))
        self.assertFalse(self.refused(str(mismatch.exception)))
        log.assert_called_once_with(f"Matched the import refusal: {reason}")
        self.assertFalse(self.refused(log.call_args.args[0]))


class SealWaitTests(unittest.TestCase):
    def setUp(self):
        on_product(self, "ovcs")
        self.patcher, self.client, _, _ = runtime_modules()
        self.addCleanup(self.patcher.stop)
        from scripts.e2e.robot.battery.common.BatteryElection import BatteryElection

        self.library = BatteryElection()
        self.library.client = self.client
        self.library.event = "event"
        self.style = {"election_id": "e1", "area_id": "a1", "contests": [{}]}
        self.library.published_styles = lambda: [self.style]
        self.library.admin = mock.Mock()

    def seals(self, *rows):
        self.library.admin.query.return_value = {"rows": list(rows)}

    def test_an_event_that_does_not_seal_never_waits(self):
        self.library.seal_policy = lambda: "do-not-seal"
        self.library.wait_for_ballot_box_seals()
        self.library.admin.query.assert_not_called()

    def test_seal_at_close_waits_for_every_published_box_on_the_board(self):
        self.library.seal_policy = lambda: "seal-at-close"
        self.seals({"election_id": "e1", "area_id": "a1", "status": "published"})
        self.library.wait_for_ballot_box_seals(timeout=1)
        self.seals({"election_id": "e1", "area_id": "a1", "status": "sealed"})
        with self.assertRaisesRegex(AssertionError, "Last observed seals"):
            with mock.patch("time.sleep"):
                self.library.wait_for_ballot_box_seals(timeout=0)

    def test_only_fully_acclaimed_styles_have_no_ballot_box(self):
        self.library.seal_policy = lambda: "seal-at-close"
        self.style["contests"] = [{"is_acclaimed": True}]
        self.seals()
        self.library.wait_for_ballot_box_seals(timeout=1)
        self.style["contests"].append({"is_acclaimed": False})
        with self.assertRaisesRegex(AssertionError, "Last observed seals"):
            self.library.wait_for_ballot_box_seals(timeout=0)

    def test_release_has_no_seals_to_wait_for(self):
        on_product(self, "release-10.1")
        self.library.seal_policy = mock.Mock()
        self.library.wait_for_ballot_box_seals()
        self.library.seal_policy.assert_not_called()
        self.library.admin.query.assert_not_called()

    def test_a_failed_seal_fails_the_case(self):
        self.library.seal_policy = lambda: "seal-at-close"
        self.seals({"election_id": "e1", "area_id": "a1", "status": "failed",
                    "failure_reason": "synthetic"})  # fmt: skip
        with self.assertRaisesRegex(AssertionError, "seal failed: synthetic"):
            self.library.wait_for_ballot_box_seals(timeout=1)


class RuntimeClientTests(unittest.TestCase):
    def setUp(self):
        self.patcher, self.client, self.bootstrap, self.voting = runtime_modules()
        self.addCleanup(self.patcher.stop)

    def response(self, status, body):
        return self.client.Response(status, {}, body if isinstance(body, bytes) else json.dumps(body).encode(), "u")

    def test_the_voter_status_names_the_ballots_as_both_releases_do(self):
        portal = object.__new__(self.voting.Portal)
        portal.election_event_id = "event"
        rows = [{"id": "v", "election_id": "e1", "status": "valid"}]
        with mock.patch.object(self.voting.Hasura, "query", return_value={"cast_votes": rows}):
            status = portal.status("token")
        self.assertEqual(status["sequent_backend_cast_vote"], rows)
        self.assertEqual(status["cast_votes"], rows)

    def test_unpublished_or_unreadable_keys_are_not_yet_published(self):
        for answer in (self.response(404, b"missing"), self.response(200, b"<html>")):
            with mock.patch.object(self.bootstrap, "http_get", return_value=answer):
                self.assertEqual(self.bootstrap.published_kids(), set())
        with mock.patch.object(self.bootstrap, "http_get", return_value=self.response(503, b"")):
            self.assertEqual(self.bootstrap.realm_signing_kids(), set())
        keys = {"keys": [{"kid": "k1", "use": "sig"}, {"kid": "k2", "use": "enc"}]}
        with mock.patch.object(self.bootstrap, "http_get", return_value=self.response(200, keys)):
            self.assertEqual(self.bootstrap.realm_signing_kids(), {"k1"})

    def test_the_administrator_is_enrolled_only_when_not_set_up(self):
        not_set_up = self.client.PasswordGrantError(
            "api-key-client", "admin",
            {"error": "invalid_grant", "error_description": "Account is not fully set up"},
        )  # fmt: skip
        with mock.patch.object(self.bootstrap, "admin_token", return_value="token"), \
                mock.patch.object(self.bootstrap, "enroll_mfa") as enroll:  # fmt: skip
            self.assertFalse(self.bootstrap.enroll_admin_mfa(mock.Mock()))
        enroll.assert_not_called()
        with mock.patch.object(self.bootstrap, "admin_token", side_effect=not_set_up), \
                mock.patch.object(self.bootstrap, "enroll_mfa", return_value=True) as enroll:  # fmt: skip
            self.assertTrue(self.bootstrap.enroll_admin_mfa(mock.Mock()))
        enroll.assert_called_once()
        wrong = self.client.PasswordGrantError("api-key-client", "admin", {"error": "invalid_grant"})
        with mock.patch.object(self.bootstrap, "admin_token", side_effect=wrong):
            with self.assertRaises(self.client.PasswordGrantError):
                self.bootstrap.enroll_admin_mfa(mock.Mock())

    def test_a_hasura_that_rejects_tenant_tokens_asks_run_sh_for_a_restart(self):
        self.assertEqual(self.bootstrap.HASURA_RESTART_NEEDED, 3)
        steps = dict(
            tenant_row=mock.DEFAULT, realm_signing_kids=mock.DEFAULT, published_kids=mock.DEFAULT,
            configure_api_client=mock.DEFAULT, set_admin_password=mock.DEFAULT, enroll_admin_mfa=mock.DEFAULT,
            hasura_accepts_admin_token=mock.DEFAULT, Keycloak=mock.DEFAULT,
        )  # fmt: skip
        # bootstrap.py is each product branch's own: only OVCS registers runner clients.
        if hasattr(self.bootstrap, "configure_runner_clients"):
            steps["configure_runner_clients"] = mock.DEFAULT
        with tempfile.TemporaryDirectory() as directory, \
                mock.patch.object(self.bootstrap, "OUTPUT", Path(directory)), \
                mock.patch.multiple(self.bootstrap, **steps) as mocked, \
                mock.patch.object(self.bootstrap, "wait_until",
                                  side_effect=[{"id": "t"}, {"k"}, True, TimeoutError("rejected")]):  # fmt: skip
            mocked["enroll_admin_mfa"].return_value = False
            self.assertEqual(self.bootstrap.main(), 3)


class ReloadSafetyTests(unittest.TestCase):
    def test_the_battery_keywords_import_without_a_stack(self):
        module = importlib.import_module("scripts.e2e.robot.battery.common.BatteryElection")
        self.assertTrue(hasattr(module.BatteryElection, "stored_ballots"))
        self.assertTrue(hasattr(module.BatteryElection, "voters_by_channel"))


if __name__ == "__main__":
    unittest.main()
