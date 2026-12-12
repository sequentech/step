# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
import copy
import json
import unittest
from unittest.mock import patch

from scripts.e2e.journeys import fixtures
from scripts.e2e.robot.telephone import ivr_fixture as ivr


def battery_event():
    return fixtures.election_event("http://127.0.0.1:3000", "telephone-test")


class CanonicalParts(unittest.TestCase):
    """The telephone case's event carries the public telephone fixture's IVR parts, field for field."""

    def setUp(self):
        self.canonical = ivr.canonical()

    def test_the_battery_event_alone_lacks_the_service_account(self):
        with self.assertRaises(AssertionError):
            ivr.check_parts(battery_event(), self.canonical, "tenant")

    def test_the_prepared_event_matches_the_canonical_parts(self):
        document = battery_event()
        ivr.apply_parts(document, self.canonical, "tenant")
        ivr.check_parts(document, self.canonical, "tenant")
        (user,) = [u for u in document["keycloak_event_realm"]["users"] if u["username"] == ivr.SERVICE_USER]
        self.assertEqual(user["attributes"]["tenant-id"], ["tenant"])
        self.assertEqual(user["realmRoles"], ivr.service_user(self.canonical)["realmRoles"])
        annotations = document["election_event"]["annotations"]
        for key in ivr.EVENT_ANNOTATIONS:
            self.assertEqual(annotations[key], self.canonical["election_event"]["annotations"][key])

    def test_drift_in_a_service_role_fails(self):
        document = battery_event()
        ivr.apply_parts(document, self.canonical, "tenant")
        drifted = copy.deepcopy(self.canonical)
        ivr.service_user(drifted)["realmRoles"].remove("election-event-read")
        with self.assertRaises(AssertionError):
            ivr.check_parts(document, drifted, "tenant")

    def test_no_client_secret_is_carried(self):
        document = battery_event()
        ivr.apply_parts(document, self.canonical, "tenant")
        for client in ivr.clients(document):
            self.assertTrue(set(client.get("secret") or "*") <= {"*"})
        self.assertNotIn("credentials", ivr.service_user(document) or {})


class Probe(unittest.TestCase):
    def test_the_probe_reads_with_the_simulators_election_event_role(self):
        answers = [(200, {"access_token": "test"}), (200, {"election_event": [{"id": "event"}]})]
        with patch.object(ivr, "_request", side_effect=answers) as request:
            self.assertIsNone(ivr.probe("https://login", "realm", "client", "secret", "https://api/v1/graphql", "event"))
        read = request.call_args.args[0]
        self.assertEqual(read.get_header("X-hasura-role"), "election-event-read")
        self.assertEqual(read.full_url, "https://api/api/rest/ivr/election-events/event")

    def test_a_rest_error_names_the_code_without_the_message(self):
        finding = ivr.diagnose(200, None, 400, {"code": "validation-failed", "error": "private text"})
        self.assertIn("validation-failed", finding)
        self.assertNotIn("private text", finding)

    def test_a_readable_event_is_no_finding(self):
        self.assertIsNone(ivr.diagnose(200, None, 200, {"election_event": [{"id": "e"}]}))

    def test_a_refused_service_token(self):
        found = ivr.diagnose(401, "unauthorized_client", None, None)
        self.assertIn("ivr-service token", found)
        self.assertIn("unauthorized_client", found)

    def test_an_invalid_jwt_is_told_apart(self):
        found = ivr.diagnose(200, None, 200, {"errors": [{"extensions": {"code": "invalid-jwt"}, "message": "x"}]})
        self.assertIn("invalid-jwt", found)
        self.assertIn("signing key", found)

    def test_an_empty_read_is_a_permission_finding(self):
        found = ivr.diagnose(200, None, 200, {"election_event": []})
        self.assertIn("no row", found)

    def test_an_unexpected_status_names_it_without_the_body(self):
        found = ivr.diagnose(200, None, 401, {"errors": [{"extensions": {"code": "access-denied"}, "message": "secret detail"}]})
        self.assertIn("401", found)
        self.assertIn("access-denied", found)
        self.assertNotIn("secret detail", found)


if __name__ == "__main__":
    unittest.main()
