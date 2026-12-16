# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline tests of the journeys' bootstrap and clients, without a stack.

Restored from RuntimeClientTests in the removed
scripts/e2e/robot/battery/common/test_battery_election.py.

python3 -m unittest scripts.e2e.journeys.test_runtime_client
"""

import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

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


def runtime_modules():
    """client and bootstrap read their endpoints on import; give them synthetic ones."""
    patcher = mock.patch.dict(os.environ, SYNTHETIC_ENV)
    patcher.start()
    from scripts.e2e.journeys import bootstrap, client

    return patcher, client, bootstrap


class RuntimeClientTests(unittest.TestCase):
    def setUp(self):
        self.patcher, self.client, self.bootstrap = runtime_modules()
        self.addCleanup(self.patcher.stop)

    def response(self, status, body):
        return self.client.Response(status, {}, body if isinstance(body, bytes) else json.dumps(body).encode(), "u")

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


if __name__ == "__main__":
    unittest.main()
