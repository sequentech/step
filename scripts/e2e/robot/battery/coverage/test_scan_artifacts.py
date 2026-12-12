# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""OVCS rules of scan_artifacts.py on synthetic results directories."""

import tempfile
import unittest
from pathlib import Path

from scripts.e2e.robot.battery.coverage import scan_artifacts

# Synthetic values only; none is a credential of any environment.
ENV = """# development
CLOUDFLARE_API_KEY=synthetic-api-key-value-0001
SSP_SECRET_SALT=synthetic-salt-value-0002
AWS_SM_KEY_PREFIX=not-a-secret-prefix
KEYCLOAK_ADMIN_PASSWORD=synthetic-admin-value-0003
"""


class ScanTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.base = Path(directory.name)
        env = self.base / "env"
        env.write_text(ENV)
        self.secrets = scan_artifacts.configured_secrets(env)
        self.results = self.base / "results"
        self.results.mkdir()

    def found(self, name, text):
        (self.results / name).write_text(text)
        return [description for _, description in scan_artifacts.findings(self.results, self.secrets)]

    def test_api_keys_and_salts_are_configured_secrets_but_key_prefixes_are_not(self):
        self.assertIn("synthetic-api-key-value-0001", self.secrets)
        self.assertIn("synthetic-salt-value-0002", self.secrets)
        self.assertIn("synthetic-admin-value-0003", self.secrets)
        self.assertNotIn("not-a-secret-prefix", self.secrets)

    def test_a_configured_api_key_in_a_report_is_refused(self):
        found = self.found("output.xml", "<msg>key synthetic-api-key-value-0001</msg>")
        self.assertEqual(found, ["value of CLOUDFLARE_API_KEY"])

    def test_the_signer_policy_and_its_source_links_are_public_references(self):
        field = "electoral_log_signer_policy"
        stem = field.removesuffix("_signer_policy")
        name = "ELECTORAL_LOG_PG_PASSWORD"
        self.secrets[stem] = name
        refs = (
            f"event.presentation.{field} services/{stem}_signers.rs:15 "
            f"services/{stem}_board.rs routes/voter_{stem}.rs:1"
        )
        self.assertEqual(self.found("coverage.md", refs), [])
        for extra in (stem, f"password={stem}", f"postgres://db:{stem}@host",
                      f"{field}_extra", f"unrelated_{field}", f"{stem}_board.rs", f"{stem}_signers"):
            with self.subTest(kind=extra.replace(stem, "stem")):
                self.assertEqual(self.found("coverage.md", f"{refs} {extra}"), [f"value of {name}"])
        # A different secret and a changed database password retain the full substring check.
        self.secrets[stem] = "ANOTHER_PASSWORD"
        self.assertEqual(self.found("coverage.md", refs), ["value of ANOTHER_PASSWORD"])
        self.secrets = {field: name}
        self.assertEqual(self.found("coverage.md", refs), [f"value of {name}"])

    def test_a_private_key_block_is_refused(self):
        found = self.found("coverage.md", "-----BEGIN EC PRIVATE KEY-----\nAAAA\n-----END EC PRIVATE KEY-----\n")
        self.assertEqual(found, ["private key"])
        self.assertEqual(self.found("coverage.md", "-----BEGIN PRIVATE KEY-----\n"), ["private key"])

    def test_a_public_key_is_not_refused(self):
        self.assertEqual(self.found("coverage.md", "-----BEGIN PUBLIC KEY-----\nAAAA\n"), [])

    def test_a_clean_report_passes(self):
        self.assertEqual(self.found("coverage.md", "# Configuration battery coverage\n245 OVCS rows\n"), [])


if __name__ == "__main__":
    unittest.main()
