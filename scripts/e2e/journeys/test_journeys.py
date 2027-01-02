# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""Backend journeys, run in order against one fresh stack (scripts/e2e/run.sh).

Each journey builds on the previous ones and is skipped when one it needs did
not pass. Skipped journeys fail the run; every scenario must pass.
"""

import base64
import collections
import copy
import csv
import io
import hashlib
import json
import re
import secrets
import subprocess
import unittest
import uuid
import zipfile
from datetime import datetime, timezone
from pathlib import Path

from . import bootstrap, fixtures, transmission, voters_who_voted
from .client import (
    B4_URL,
    ENV,
    OUTPUT,
    ROOT,
    S3_URL,
    TENANT_ID,
    TENANT_REALM,
    Hasura,
    GraphQLError,
    Http,
    Keycloak,
    StepCli,
    StepCliError,
    event_realm,
    http_get,
    jwt_claims,
    wait_until,
)
from .voting import Portal, candidate_name

ELECTORAL_LOG = """
query ($eventId: String) {
  listElectoralLog(election_event_id: $eventId, limit: 500, offset: 0) {
    total { aggregate { count } }
    items { statement_kind user_id }
  }
}"""

# The selection root the admin portal's EditUserForm sends
# (packages/admin-portal/src/queries/EditUser.ts).
EDIT_USER = """
mutation ($body: EditUsersInput!) {
  edit_user(body: $body) {
    user { id first_name attributes }
    task_execution { id }
  }
}"""

# A voter's identity document, as the biometric enrollment stores it.
ID_CARD_TYPE = "sequent.read-only.id-card-type"
ID_CARD_NUMBER = "sequent.read-only.id-card-number"
ID_CARD_VERIFIED = "sequent.read-only.id-card-number-validated"
IDENTITY_DOCUMENT = (ID_CARD_TYPE, ID_CARD_NUMBER, ID_CARD_VERIFIED)


class State:
    """What earlier journeys produced; `passed` names the journeys that passed."""

    def __init__(self):
        self.passed = set()


class BackendJourneys(unittest.TestCase):
    state = State()

    @classmethod
    def setUpClass(cls):
        OUTPUT.mkdir(parents=True, exist_ok=True)
        cls.state = State()
        cls.tag = uuid.uuid4().hex[:8]
        cls.keycloak = Keycloak()
        cls.admin = Hasura.admin()
        cls.cli = StepCli()

    # Helpers

    def requires(self, *journeys):
        missing = [journey for journey in journeys if journey not in self.state.passed]
        if missing:
            self.skipTest(f"needs {', '.join(missing)}")

    def passed(self, journey):
        self.state.passed.add(journey)

    def verify_public_transcripts(
        self, event_id, ballot_ciphertexts=None, tally_session_id=None
    ):
        """An anonymous Chromium observer verifies all real public proofs."""
        controller = ENV.get("STEP_E2E_BROWSER_TRUSTEES_URL") or ENV.get(
            "STEP_E2E_SERVER_CUSTODY_BROWSER_URL"
        )
        # The browser-trustees controller replaces the `boardUrl` sent below
        # with its same-origin /b4 (Harvest's public route); the server-custody
        # observer's static origin has no forward, so it reads b4 directly.
        if not controller:
            return
        boards = self.admin.query(
            """query ($event: uuid!) {
              sequent_backend_protocol_board(where: {election_event_id: {_eq: $event}}) {
                id name parent_id manager_message tally_session_id batch
              }
            }""",
            {"event": event_id},
        )["sequent_backend_protocol_board"]
        parents = {b["id"]: b for b in boards if b["parent_id"] is None}
        self.assertTrue(parents)
        children = [b for b in boards if b["parent_id"] is not None]
        self.assertTrue(children)
        inclusion_checked = False

        def encoded(message):
            self.assertTrue(message.startswith("\\x"))
            return base64.b64encode(bytes.fromhex(message[2:])).decode()

        # The admin portal's verification reads its anchors through Harvest:
        # every tally board of each session, with the stored messages.
        published = {}
        api = Hasura(token=self.admin_token(), role="tally-results-read")
        for session in {child["tally_session_id"] for child in children}:
            listed = api.query(
                """query ($event: String!, $session: String!) {
                  get_tally_public_verification_boards(
                    election_event_id: $event, tally_session_id: $session
                  ) {
                    boards {
                      dkg_board tally_board batch configuration_message ballots_message
                    }
                  }
                }""",
                {"event": event_id, "session": session},
            )["get_tally_public_verification_boards"]["boards"]
            batches = [board["batch"] for board in listed]
            self.assertEqual(batches, sorted(batches))
            published.update({board["tally_board"]: board for board in listed})
        self.assertEqual(set(published), {child["name"] for child in children})

        for child in children:
            parent = parents[child["parent_id"]]
            board = published[child["name"]]
            self.assertEqual(
                board,
                {
                    "dkg_board": parent["name"],
                    "tally_board": child["name"],
                    "batch": child["batch"],
                    "configuration_message": encoded(parent["manager_message"]),
                    "ballots_message": encoded(child["manager_message"]),
                },
            )
            anchors = {
                "ballot_ciphertexts": [],
            }
            result = Http().request(
                "POST",
                controller + "/verify",
                json_body={
                    "boardUrl": B4_URL,
                    "dkgBoard": parent["name"],
                    "tallyBoard": child["name"],
                    "configurationMessage": board["configuration_message"],
                    "ballotsMessage": board["ballots_message"],
                    "anchors": anchors,
                },
            )
            self.assertEqual(result.status, 200, result.text)
            result = result.json()
            self.assertEqual(result["report"]["status"], "verified", result["report"])
            # The admin portal verifies the messages Harvest reads for it: the
            # same ones the observer read from the board itself. A token per
            # board: each browser verification above can take a while.
            reader = Hasura(token=self.admin_token(), role="tally-results-read")
            served = reader.query(
                """query ($event: String!, $session: String!, $board: String!) {
                  get_tally_public_verification_transcript(
                    election_event_id: $event, tally_session_id: $session,
                    tally_board: $board
                  ) { dkg_messages tally_messages }
                }""",
                {
                    "event": event_id,
                    "session": child["tally_session_id"],
                    "board": child["name"],
                },
            )["get_tally_public_verification_transcript"]
            self.assertEqual(
                served,
                {
                    "dkg_messages": result["transcript"]["dkg_messages"],
                    "tally_messages": result["transcript"]["tally_messages"],
                },
            )
            self.assertEqual(
                result["report"]["ballot_count"], len(result["report"]["plaintexts"])
            )
            self.assertEqual(result["wrongAnchor"]["status"], "invalid")
            self.assertEqual(result["wrongTally"]["status"], "invalid")
            self.assertEqual(result["truncated"]["status"], "incomplete")
            if (
                ballot_ciphertexts
                and result["report"]["ballot_count"]
                and (
                    tally_session_id is None
                    or child["tally_session_id"] == tally_session_id
                )
            ):
                anchors["ballot_ciphertexts"] = ballot_ciphertexts
                response = Http().request(
                    "POST",
                    controller + "/verify",
                    json_body={
                        "boardUrl": B4_URL,
                        "dkgBoard": parent["name"],
                        "tallyBoard": child["name"],
                        "configurationMessage": board["configuration_message"],
                        "ballotsMessage": board["ballots_message"],
                        "anchors": anchors,
                    },
                )
                self.assertEqual(response.status, 200, response.text)
                result = response.json()
                self.assertEqual(
                    result["report"]["status"], "verified", result["report"]
                )
                self.assertTrue(
                    all(
                        b["occurrences"] == 1
                        for b in result["report"]["ballot_inclusions"]
                    )
                )
                inclusion_checked = True
            evidence = OUTPUT / "public-verifier" / child["name"]
            evidence.mkdir(parents=True, exist_ok=True)
            for name in ("transcript", "anchors", "report"):
                (evidence / f"{name}.json").write_text(
                    json.dumps(result[name], indent=2)
                )
        if ballot_ciphertexts:
            self.assertTrue(
                inclusion_checked,
                "the cast ballot must occur in a nonempty verified batch",
            )

    def step(self, *args, **kwargs):
        """Run an administrator command with a fresh login (gold operations need one)."""
        bootstrap.configure_step_cli(self.cli)
        return self.cli.step(*args, **kwargs)

    def admin_token(self):
        return bootstrap.admin_token(self.keycloak)

    def electoral_log(self, event_id):
        data = Hasura(token=self.admin_token()).query(
            ELECTORAL_LOG, {"eventId": event_id}
        )["listElectoralLog"]
        return collections.Counter(item["statement_kind"] for item in data["items"])

    def assert_imported_monitoring_defaults(self, event_id):
        """Imports expose the same configured dashboards as normal creation."""
        data = Hasura(token=self.admin_token(), role="monitoring-view").query(
            """query ($event: uuid!) {
              monitoringListDashboards(election_event_id: $event) {
                mode preset { id } dashboards { id }
              }
            }""",
            {"event": event_id},
        )["monitoringListDashboards"]
        self.assertEqual(data["mode"], "CONFIGURED")
        self.assertEqual(data["preset"]["id"], "comelec")
        self.assertIn("overview", [dashboard["id"] for dashboard in data["dashboards"]])

    def wait_for_log(self, event_id, expected, timeout=120):
        """Wait until the electoral log holds at least `expected` entries per kind."""

        def complete():
            counts = self.electoral_log(event_id)
            return (
                counts
                if all(counts[kind] >= count for kind, count in expected.items())
                else None
            )

        try:
            return wait_until(
                f"electoral log entries {dict(expected)}",
                complete,
                timeout=timeout,
                interval=3,
            )
        except TimeoutError as error:
            raise AssertionError(
                f"{error}; found {dict(self.electoral_log(event_id))}"
            ) from error

    def event_rows(self, query, **variables):
        return self.admin.query(query, {"event": self.state.event_id, **variables})

    def set_election_external_id(self, election_id, external_id):
        updated = self.admin.query(
            """mutation ($id: uuid!, $external_id: String) {
              update_sequent_backend_election(where: {id: {_eq: $id}}, _set: {external_id: $external_id}) { affected_rows }
            }""",
            {"id": election_id, "external_id": external_id},
        )["update_sequent_backend_election"]
        self.assertEqual(updated["affected_rows"], 1)

    def assert_rejected(self, errors, code, message):
        self.assertIsNotNone(errors, "the vote was accepted")
        self.assertEqual(
            [(e.get("extensions") or {}).get("code") for e in errors], [code], errors
        )
        self.assertEqual(errors[0]["message"], message)

    def import_event(self, document, name):
        path = self.cli.directory / f"{name}.json"
        path.write_text(json.dumps(document))
        return StepCli.last_id(
            self.step("import-election", "--file-path", str(path), "--is-local")
        )

    def import_tasks(self, since):
        """Import task executions the tenant started since `since`."""
        return self.admin.query(
            """query ($tenant: uuid!, $since: timestamptz!) {
              sequent_backend_tasks_execution(where: {tenant_id: {_eq: $tenant}, type: {_eq: "IMPORT_ELECTION_EVENT"},
                                                      created_at: {_gte: $since}}) { execution_status logs }
            }""",
            {"tenant": TENANT_ID, "since": since.isoformat()},
        )["sequent_backend_tasks_execution"]

    def voter_votes(self, username):
        """The voter's own cast votes in the event's ballot box, in the order cast."""
        token = self.state.portal.login(username)
        return Hasura(token=token).query(
            """query ($event: String!) {
              get_voter_cast_votes(election_event_id: $event) { area_id election_id status }
            }""",
            {"event": self.state.event_id},
        )["get_voter_cast_votes"]

    def vote(self, voter, candidate, token=None):
        """Cast as `voter` from its own session; returns (receipt, errors)."""
        portal = self.state.portal
        token = token or portal.login(voter)
        (file,) = portal.status(token)["get_ballot_files_urls"]["files"]
        style, _ = portal.ballot_style(file)
        ballot = portal.encrypt(style, candidate)
        receipt, errors = portal.cast(token, ballot)
        if receipt:
            self.assertEqual(receipt["ballot_id"], ballot["ballotId"])
            self.assertEqual(receipt["election_id"], ballot["electionId"])
            self.state.accepted.append(
                (voter, style["area_id"], style["contests"][0]["id"], candidate)
            )
        else:
            self.state.rejected += 1
        return receipt, errors

    def custody_browser_call(
        self,
        browser_url,
        operation,
        name,
        event_id,
        ceremony_id,
        tally_id=None,
        extra=None,
    ):
        """Run a server-custody controller operation as trustee member `name`."""
        # Use the repository's synthetic OTP mode only during real UI login;
        # restore the realm's actual configuration even on browser failure.
        config = bootstrap.email_otp_config(self.keycloak)
        original = config["config"].get("test-mode", "false")
        config["config"]["test-mode"] = "true"
        self.keycloak.admin(
            "PUT",
            f"{TENANT_REALM}/authentication/config/{config['id']}",
            config,
            expect=(204,),
        )
        try:
            response = Http().post(
                browser_url + operation,
                json_body={
                    "name": name,
                    "password": ENV[f"{name.upper()}_PASSWORD"],
                    "eventId": event_id,
                    "ceremonyId": ceremony_id,
                    "tallyId": tally_id,
                    "otp": config["config"].get("test-mode-code", "123456"),
                    **(extra or {}),
                },
                timeout=180,
            )
            self.assertEqual(response.status, 200, response.body.decode())
            return response.json()
        finally:
            config["config"]["test-mode"] = original
            self.keycloak.admin(
                "PUT",
                f"{TENANT_REALM}/authentication/config/{config['id']}",
                config,
                expect=(204,),
            )

    def enroll_authenticator(self, name):
        """Give member `name` an authenticator app keyed for this run only,
        and return its key.

        The custody step-up (gold-mfa at gold's level) asks for the app's
        code, and the browser checks it asks for no password.
        """
        key = secrets.token_hex(10)
        user = self.keycloak.user(TENANT_REALM, name)
        updated = copy.deepcopy(user)
        updated["credentials"] = [
            {
                "type": "otp",
                "userLabel": "e2e authenticator",
                "secretData": json.dumps({"value": key}),
                "credentialData": json.dumps(
                    {
                        "subType": "totp",
                        "digits": 6,
                        "counter": 0,
                        "period": 30,
                        "algorithm": "HmacSHA1",
                    }
                ),
            }
        ]
        self.keycloak.admin(
            "PUT", f"{TENANT_REALM}/users/{user['id']}", updated, expect=(204,)
        )
        return key

    def allow_custody_browser(self, browser_url):
        """Let the server-custody controller's portal origin sign in."""
        health = Http().get(browser_url + "/health").json()
        admin_origin = health["adminOrigin"]
        clients = self.keycloak.admin(
            "GET", f"{TENANT_REALM}/clients?clientId=admin-portal"
        )
        self.assertEqual(len(clients), 1)
        client = clients[0]
        client["redirectUris"] = [
            *client.get("redirectUris", []),
            admin_origin + "/*",
        ]
        client["webOrigins"] = [*client.get("webOrigins", []), admin_origin]
        self.keycloak.admin(
            "PUT", f"{TENANT_REALM}/clients/{client['id']}", client, expect=(204,)
        )

    # Journeys

    def test_1_super_tenant_bootstrap(self):
        """The stack's beat and windmill created the super tenant's realm, row and JWKS."""
        (tenant,) = self.admin.query(
            "query ($id: uuid!) { sequent_backend_tenant(where: {id: {_eq: $id}}) { id slug is_active } }",
            {"id": TENANT_ID},
        )["sequent_backend_tenant"]
        self.assertEqual(tenant["slug"], ENV["ENV_SLUG"].lower())
        self.assertTrue(tenant["is_active"])

        # insert_tenant renames the imported realm after the tenant slug.
        realm = self.keycloak.admin("GET", TENANT_REALM)
        self.assertEqual(realm["displayName"], tenant["slug"])

        jwks = http_get(
            f"{S3_URL}/{ENV['AWS_S3_PUBLIC_BUCKET']}/{ENV['AWS_S3_JWKS_CERTS_PATH']}"
        )
        self.assertEqual(jwks.status, 200)
        kids = bootstrap.realm_signing_kids()
        self.assertTrue(kids)
        self.assertLessEqual(kids, {key["kid"] for key in jwks.json()["keys"]})
        # Written by windmill with its cache policy, unlike the empty seed file.
        self.assertEqual(
            jwks.headers.get("Cache-Control"), ENV["AWS_S3_JWKS_CACHE_POLICY"]
        )

        token = self.admin_token()
        claims = jwt_claims(token)["https://hasura.io/jwt/claims"]
        self.assertEqual(claims["x-hasura-tenant-id"], TENANT_ID)
        rows = Hasura(token=token).query("{ sequent_backend_tenant { id } }")[
            "sequent_backend_tenant"
        ]
        self.assertEqual(rows, [{"id": TENANT_ID}])

        # Control: Hasura verifies the signature against that JWKS.
        header, payload, signature = token.split(".")
        forged = f"{header}.{payload}.{signature[:-4]}{'AAAA' if signature[-4:] != 'AAAA' else 'BBBB'}"
        errors = (
            Hasura(token=forged)
            .execute("{ sequent_backend_tenant { id } }")
            .get("errors")
        )
        self.assertEqual([e["extensions"]["code"] for e in errors], ["invalid-jwt"])
        self.passed("journey 1")

    def test_2_import_election_event(self):
        """Importing an event creates its elections, contests, areas, board and electoral log."""
        self.requires("journey 1")
        document = fixtures.election_event(ENV["VOTING_PORTAL_URL"], self.tag)
        self.state.document = document
        started = datetime.now(timezone.utc)
        event_id = self.import_event(document, "event")
        self.state.event_id = event_id

        data = self.event_rows(
            """query ($event: uuid!) {
              sequent_backend_election_event(where: {id: {_eq: $event}}) { tenant_id presentation bulletin_board_reference }
              sequent_backend_election(where: {election_event_id: {_eq: $event}}) { id external_id num_allowed_revotes presentation }
              sequent_backend_contest(where: {election_event_id: {_eq: $event}}) { id election_id presentation }
              sequent_backend_area(where: {election_event_id: {_eq: $event}}) { id name }
              sequent_backend_area_contest(where: {election_event_id: {_eq: $event}}) { area_id contest_id }
              sequent_backend_candidate(where: {election_event_id: {_eq: $event}}) { id contest_id presentation }
              sequent_backend_protocol_board(where: {election_event_id: {_eq: $event}}) { id }
            }"""
        )
        (event,) = data["sequent_backend_election_event"]
        self.assertEqual(event["tenant_id"], TENANT_ID)
        self.assertEqual(
            fixtures.display_name(event),
            fixtures.display_name(document["election_event"]),
        )

        elections = {
            fixtures.display_name(e): e for e in data["sequent_backend_election"]
        }
        self.assertEqual(sorted(elections), ["E2E grace election", "E2E main election"])
        main, grace = elections["E2E main election"], elections["E2E grace election"]
        self.assertEqual(main["external_id"], f"e2e-main-{self.tag}")
        self.assertIsNone(grace["external_id"])
        self.assertEqual(main["num_allowed_revotes"], fixtures.MAIN_ALLOWED_VOTES)
        self.state.elections = {"main": main["id"], "grace": grace["id"]}

        areas = {a["name"]: a["id"] for a in data["sequent_backend_area"]}
        self.assertEqual(sorted(areas), sorted(spec.name for spec in fixtures.AREAS))
        contests = {
            fixtures.display_name(c): c for c in data["sequent_backend_contest"]
        }
        self.assertEqual(
            sorted(contests), sorted(spec.contest for spec in fixtures.AREAS)
        )
        links = {
            (link["area_id"], link["contest_id"])
            for link in data["sequent_backend_area_contest"]
        }
        candidates = collections.defaultdict(dict)
        for candidate in data["sequent_backend_candidate"]:
            candidates[candidate["contest_id"]][fixtures.display_name(candidate)] = (
                candidate["id"]
            )
        self.state.areas, self.state.contests, self.state.candidates = {}, {}, {}
        for spec in fixtures.AREAS:
            contest = contests[spec.contest]
            self.assertEqual(
                contest["election_id"], self.state.elections[spec.election]
            )
            self.assertIn((areas[spec.name], contest["id"]), links)
            self.assertEqual(sorted(candidates[contest["id"]]), sorted(spec.candidates))
            self.state.areas[spec.key] = areas[spec.name]
            self.state.contests[spec.key] = contest["id"]
            self.state.candidates[spec.key] = candidates[contest["id"]]
        self.assertEqual(len(links), len(fixtures.AREAS))
        self.assertEqual(
            [task["execution_status"] for task in self.import_tasks(started)],
            ["SUCCESS"],
        )

        self.assertTrue(event["bulletin_board_reference"]["database_name"])
        # Protocol boards are created by the native key ceremony, after import.
        self.assertEqual(data["sequent_backend_protocol_board"], [])

        self.assertEqual(
            self.keycloak.admin("GET", event_realm(event_id))["realm"],
            event_realm(event_id),
        )
        # Initial dashboards are recorded once using the new event's system key.
        self.assert_imported_monitoring_defaults(event_id)
        self.assertEqual(
            self.wait_for_log(event_id, {"MonitoringConfigChanged": 1}),
            collections.Counter({"MonitoringConfigChanged": 1}),
        )
        # An unknown event never reads another event's records.
        self.assertEqual(self.electoral_log(str(uuid.uuid4())), collections.Counter())
        self.passed("journey 2")

    def test_2b_invalid_event_document_is_rejected(self):
        """A bundle whose area links a contest it does not contain is refused before any import."""
        self.requires("journey 2")
        broken = fixtures.dangling_contest_link(self.state.document)
        path = self.cli.directory / "invalid-event.json"
        path.write_text(json.dumps(broken))
        bootstrap.configure_step_cli(self.cli)
        started = datetime.now(timezone.utc)
        code, output = self.cli.run(
            "step",
            "import-election",
            "--file-path",
            str(path),
            "--is-local",
            check=False,
        )
        self.assertNotEqual(code, 0, output)
        last = len(broken["area_contests"]) - 1
        self.assertIn("The election event bundle cannot be imported", output)
        self.assertIn(
            f"area_contests[{last}].contest_id: points at a contest that is not in the bundle",
            output,
        )

        name = fixtures.display_name(broken["election_event"])
        imported = self.admin.query(
            """query ($name: jsonb) {
              sequent_backend_election_event_aggregate(where: {presentation: {_contains: $name}}) { aggregate { count } }
            }""",
            {"name": {"i18n": {"en": {"name": name}}}},
        )["sequent_backend_election_event_aggregate"]["aggregate"]["count"]
        self.assertEqual(imported, 0)
        (task,) = self.import_tasks(started)
        self.assertEqual(task["execution_status"], "FAILED")
        self.assertIn(
            "points at a contest that is not in the bundle", json.dumps(task["logs"])
        )

    def test_2c_transmission_sample_ballot(self):
        """T1: the ER transmission sample configuration names area A's contest and candidates before publication."""
        self.requires("journey 2")
        changed = transmission.loader.load(
            self.admin,
            transmission.CONFIG,
            self.state.event_id,
            self.state.elections["main"],
            self.state.areas["A"],
            scope=transmission.loader.SCOPE_BALLOT,
        )
        self.assertEqual(changed, 1 + len(fixtures.AREA["A"].candidates))
        (contest,) = self.event_rows(
            """query ($event: uuid!, $contest: uuid!) {
              sequent_backend_contest(where: {election_event_id: {_eq: $event}, id: {_eq: $contest}}) {
                annotations candidates { id annotations }
              }
            }""",
            contest=self.state.contests["A"],
        )["sequent_backend_contest"]
        self.assertEqual(contest["annotations"]["miru:contest-id"], "1")
        ids = {
            candidate["id"]: candidate["annotations"]["miru:candidate-id"]
            for candidate in contest["candidates"]
        }
        self.assertEqual(
            [ids[self.state.candidates["A"][name]] for name in sorted(fixtures.AREA["A"].candidates)],
            transmission.sample_candidates(),
        )
        self.passed("journey 2c")

    def test_3_import_voters(self):
        """Imported voters become enabled Keycloak users of the event realm, in their areas."""
        self.requires("journey 2")
        voters = fixtures.census(self.tag, {"A": 4, "B": 2, "C": 2})
        authorization = {
            "A": f"e2e-main-{self.tag}",
            "B": f"e2e-main-{self.tag}",
            "C": self.state.elections["grace"],
        }
        path = self.cli.directory / "voters.csv"
        fixtures.write_census(path, voters, authorization)
        self.step(
            "import-voters",
            "--election-event-id",
            self.state.event_id,
            "--file-path",
            str(path),
            "--is-local",
        )

        realm = event_realm(self.state.event_id)
        for voter in voters:
            user = self.keycloak.user(realm, voter.username)
            self.assertTrue(user["enabled"], voter.username)
            self.assertEqual(user["email"], f"{voter.username}@example.invalid")
            self.assertEqual(
                user["attributes"]["area-id"], [self.state.areas[voter.area]]
            )
            self.assertEqual(
                user["attributes"]["authorized-election-ids"],
                [authorization[voter.area]],
            )
            groups = [
                group["name"]
                for group in self.keycloak.admin(
                    "GET", f"{realm}/users/{user['id']}/groups"
                )
            ]
            self.assertEqual(groups, [ENV["KEYCLOAK_VOTER_GROUP_NAME"]])
        for key, area_id in self.state.areas.items():
            members = self.keycloak.admin(
                "GET",
                f"{realm}/users?q=area-id:{area_id}&briefRepresentation=true&max=100",
            )
            expected = sorted(v.username for v in voters if v.area == key)
            self.assertEqual(sorted(user["username"] for user in members), expected)
        self.state.voters = {
            key: [v.username for v in voters if v.area == key]
            for key in self.state.areas
        }
        self.passed("journey 3")

    def test_4_automatic_key_ceremony(self):
        """Two trustees generate the election key; it reaches the board and the ceremony succeeds."""
        self.requires("journey 2")
        listed = self.step("list-trustees")
        pks = {name: bootstrap.trustee_public_key(name) for name in bootstrap.TRUSTEES}
        for name, pk in pks.items():
            self.assertIn(f"name={name} public_key={pk}", listed)

        event_id = self.state.event_id
        output = self.step(
            "start-key-ceremony",
            "--election-event-id",
            event_id,
            "--threshold",
            "2",
            "--automatic",
        )
        ceremony_id = StepCli.last_id(output)

        def finished():
            bootstrap.configure_step_cli(self.cli)
            out = self.cli.step(
                "get-key-ceremony-status",
                "--election-event-id",
                event_id,
                "--key-ceremony-id",
                ceremony_id,
            )
            status = re.search(r"Keys Ceremony status: (\w+)", out).group(1)
            if status in ("FAILED", "CANCELLED"):
                raise AssertionError(f"Key ceremony {status}")
            return status == "SUCCESS"

        wait_until("the automatic key ceremony", finished, timeout=600, interval=5)

        data = self.event_rows(
            """query ($event: uuid!, $tenant: uuid!) {
              sequent_backend_keys_ceremony(where: {election_event_id: {_eq: $event}}) { id execution_status threshold settings status trustee_ids }
              sequent_backend_election(where: {election_event_id: {_eq: $event}}) { keys_ceremony_id }
              sequent_backend_protocol_board(where: {election_event_id: {_eq: $event}, parent_id: {_is_null: true}}) { name keys_ceremony_id manager_message }
              sequent_backend_trustee(where: {tenant_id: {_eq: $tenant}}) { id name }
            }""",
            tenant=TENANT_ID,
        )
        (ceremony,) = data["sequent_backend_keys_ceremony"]
        self.assertEqual(ceremony["id"], ceremony_id)
        self.assertEqual(ceremony["execution_status"], "SUCCESS")
        self.assertEqual(ceremony["threshold"], 2)
        self.assertEqual(ceremony["settings"], {"policy": "automated-ceremonies"})
        trustees = {t["name"]: t["id"] for t in data["sequent_backend_trustee"]}
        self.assertEqual(
            sorted(ceremony["trustee_ids"]),
            sorted(trustees[name] for name in bootstrap.TRUSTEES),
        )
        self.assertEqual(
            sorted((t["name"], t["status"]) for t in ceremony["status"]["trustees"]),
            [(name, "KEY_GENERATED") for name in bootstrap.TRUSTEES],
        )
        public_key = ceremony["status"]["public_key"]
        self.assertTrue(public_key)
        self.assertEqual(
            {e["keys_ceremony_id"] for e in data["sequent_backend_election"]},
            {ceremony_id},
        )

        (board,) = data["sequent_backend_protocol_board"]
        self.assertEqual(board["keys_ceremony_id"], ceremony_id)
        self.assertTrue(board["manager_message"])
        self.assertTrue(ceremony["status"]["public_key_hash"])
        self.state.board = board["name"]
        messages = http_get(f"{B4_URL}/boards/{self.state.board}/messages/list").json()[
            "messages"
        ]
        self.assertGreater(len(messages), len(bootstrap.TRUSTEES))
        self.assertEqual({message["version"] for message in messages}, {"2"})

        self.wait_for_log(event_id, {"KeyGeneration": 1})
        self.state.public_key = public_key
        self.state.keys_ceremony_id = ceremony_id
        self.passed("journey 4")

    def test_5_publish_ballot_styles(self):
        """Publishing writes one private ballot style per area; each voter only gets their own."""
        self.requires("journey 3", "journey 4")
        event_id = self.state.event_id
        publication_id = StepCli.last_id(
            self.step("publish", "--election-event-id", event_id)
        )
        data = self.event_rows(
            """query ($event: uuid!) {
              sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event}}) { id is_generated published_at annotations }
              sequent_backend_ballot_style(where: {election_event_id: {_eq: $event}, deleted_at: {_is_null: true}}) { id election_id area_id ballot_publication_id ballot_eml ballot_signature }
            }"""
        )
        (publication,) = data["sequent_backend_ballot_publication"]
        self.assertEqual(publication["id"], publication_id)
        self.assertTrue(publication["is_generated"])
        self.assertIsNotNone(publication["published_at"])
        root = publication["annotations"]["ballot_files_v1"]
        self.assertTrue(
            root.startswith(
                f"tenant-{TENANT_ID}/event-{event_id}/publication-{publication_id}/"
            ),
            root,
        )

        styles = {
            (s["election_id"], s["area_id"]): s["id"]
            for s in data["sequent_backend_ballot_style"]
        }
        expected = {
            (self.state.elections[spec.election], self.state.areas[spec.key])
            for spec in fixtures.AREAS
        }
        self.assertEqual(set(styles), expected)
        self.assertEqual(
            {s["ballot_publication_id"] for s in data["sequent_backend_ballot_style"]},
            {publication_id},
        )

        self.state.portal = Portal(event_id, self.cli)
        for spec in fixtures.AREAS:
            token = self.state.portal.login(self.state.voters[spec.key][0])
            status = self.state.portal.status(token)
            self.assertEqual(status["cast_votes"], [])
            files = status["get_ballot_files_urls"]["files"]
            election_id = self.state.elections[spec.election]
            self.assertEqual(
                [(f["id"], f["election_id"]) for f in files],
                [(styles[(election_id, self.state.areas[spec.key])], election_id)],
            )
            raw_eml, wrapper = self.state.portal.ballot_eml(files[0])
            original = next(
                row
                for row in data["sequent_backend_ballot_style"]
                if row["id"] == files[0]["id"]
            )
            self.assertEqual(raw_eml, original["ballot_eml"])
            self.assertEqual(wrapper["ballot_signature"], original["ballot_signature"])
            style = json.loads(raw_eml)
            self.assertEqual(style["area_id"], self.state.areas[spec.key])
            self.assertEqual(
                [c["id"] for c in style["contests"]], [self.state.contests[spec.key]]
            )
            self.assertEqual(
                sorted(candidate_name(c) for c in style["contests"][0]["candidates"]),
                sorted(spec.candidates),
            )
            self.assertEqual(
                style["public_key"],
                {
                    "public_key": self.state.public_key,
                    "is_demo": False,
                    "keys_ceremony_id": self.state.keys_ceremony_id,
                    "configuration_id": str(uuid.UUID(self.state.keys_ceremony_id).int),
                },
            )
            self.assertEqual(wrapper["id"], files[0]["id"])
            # Ballot files are private: the same object without a signature is refused.
            self.assertEqual(
                http_get(files[0]["urls"]["style_url"].split("?")[0]).status, 403
            )
        self.wait_for_log(event_id, {"ElectionPublish": 1})
        self.passed("journey 5")

    def test_5b_publish_event_with_translations(self):
        """An event whose presentation keeps the fixture's translations publishes too."""
        self.requires("journey 2")
        document = fixtures.election_event(ENV["VOTING_PORTAL_URL"], f"{self.tag}-i18n")
        event_id = self.import_event(document, "translated-event")
        publication_id = StepCli.last_id(
            self.step("publish", "--election-event-id", event_id)
        )
        styles = self.admin.query(
            """query ($event: uuid!, $publication: uuid!) {
              sequent_backend_ballot_style_aggregate(where: {election_event_id: {_eq: $event}, ballot_publication_id: {_eq: $publication}}) { aggregate { count } }
            }""",
            {"event": event_id, "publication": publication_id},
        )["sequent_backend_ballot_style_aggregate"]["aggregate"]["count"]
        self.assertEqual(styles, len(fixtures.AREAS))

    def decrypt_archive(self, encrypted, archive, password):
        """Read the platform's encrypted ZIP through the independent CLI codec."""
        decrypted = subprocess.run(
            [
                "openssl",
                "enc",
                "-aes-256-cbc",
                "-d",
                "-in",
                str(encrypted),
                "-out",
                str(archive),
                "-pass",
                "stdin",
                "-md",
                "md5",
            ],
            input=password + "\n",
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(decrypted.returncode, 0, decrypted.stderr)
        self.assertTrue(zipfile.is_zipfile(archive))

    def test_5c_selective_native_exports_import_without_missing_board_keys(self):
        """Selective archives omit native secrets and reset unbacked key bindings."""
        self.requires("journey 5")
        for label, options in [
            ("configuration", []),
            ("publications", ["--publications"]),
            ("activity", ["--activity-logs"]),
        ]:
            with self.subTest(export=label):
                directory = self.cli.directory / ("selective-" + label)
                directory.mkdir()
                self.step(
                    "export-election-event",
                    "--election-event-id",
                    self.state.event_id,
                    *options,
                    "--output-dir",
                    str(directory),
                )
                archive = directory / "election_event_export.zip"
                self.assertTrue(archive.is_file())
                with zipfile.ZipFile(archive) as exported:
                    for name in exported.namelist():
                        if name.startswith("export_protocol_manager_keys"):
                            rows = list(
                                csv.reader(io.StringIO(exported.read(name).decode()))
                            )
                            self.assertFalse(
                                any(row[0].startswith("protocol:") for row in rows[1:]),
                                "An archive without protocol boards must not export their private manager keys",
                            )
                recovered_id = StepCli.last_id(
                    self.step(
                        "import-election", "--file-path", str(archive), "--is-local"
                    )
                )
                if label == "publications":
                    legacy = directory / "old-selective.zip"
                    with zipfile.ZipFile(archive) as source, zipfile.ZipFile(
                        legacy, "w"
                    ) as target:
                        for name in source.namelist():
                            content = source.read(name)
                            if name.startswith("export_protocol_manager_keys"):
                                content += (
                                    b"protocol:dkg_unused,unused-old-native-key\n"
                                )
                            target.writestr(name, content)
                    legacy_id = StepCli.last_id(
                        self.step(
                            "import-election", "--file-path", str(legacy), "--is-local"
                        )
                    )
                    self.assertNotEqual(legacy_id, recovered_id)

                if label == "activity":
                    legacy = directory / "old-multi-board.zip"
                    with zipfile.ZipFile(archive) as source, zipfile.ZipFile(
                        legacy, "w"
                    ) as target:
                        for name in source.namelist():
                            content = source.read(name)
                            if name.startswith("electoral_log_manifest"):
                                manifest = json.loads(content)
                                self.assertEqual(
                                    manifest["format"],
                                    "sequent-electoral-log-export-v2",
                                )
                                self.assertIn(
                                    manifest["board_log_uid"],
                                    [
                                        log["checkpoint"]["log_uid"]
                                        for log in manifest["logs"]
                                    ],
                                )
                                manifest["format"] = "sequent-electoral-log-export-v1"
                                manifest.pop("board_log_uid")
                                content = json.dumps(manifest).encode()
                            target.writestr(name, content)
                    self.assertNotEqual(
                        StepCli.last_id(
                            self.step(
                                "import-election",
                                "--file-path",
                                str(legacy),
                                "--is-local",
                            )
                        ),
                        recovered_id,
                    )

                recovered = self.admin.query(
                    """query ($event: uuid!) {
                  sequent_backend_election(where: {election_event_id: {_eq: $event}}) { keys_ceremony_id }
                  sequent_backend_keys_ceremony(where: {election_event_id: {_eq: $event}}) { id }
                  sequent_backend_protocol_board(where: {election_event_id: {_eq: $event}}) { id }
                  sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event}}) { is_generated published_at }
                }""",
                    {"event": recovered_id},
                )
                self.assertEqual(recovered["sequent_backend_keys_ceremony"], [])
                self.assertEqual(recovered["sequent_backend_protocol_board"], [])
                self.assertTrue(
                    all(
                        row["keys_ceremony_id"] is None
                        for row in recovered["sequent_backend_election"]
                    )
                )
                self.assertTrue(
                    all(
                        row["published_at"] is None
                        for row in recovered["sequent_backend_ballot_publication"]
                    )
                )
                if label == "publications":
                    self.assertTrue(recovered["sequent_backend_ballot_publication"])
                    self.assertTrue(
                        all(
                            not row["is_generated"]
                            for row in recovered["sequent_backend_ballot_publication"]
                        )
                    )

    def test_5d_native_dkg_archive_restores_keys_and_rejects_incomplete_recovery(self):
        """DKG-only recovery preserves its domain and needs every manager key."""
        self.requires("journey 5")
        api = Hasura(token=self.admin_token(), role="election-event-read")
        with self.assertRaisesRegex(
            GraphQLError, "Tally export requires bulletin_board"
        ):
            api.query(
                """mutation ($event: String!, $options: ExportOptions!) {
              export_election_event(election_event_id: $event, export_configurations: $options) { document_id }
            }""",
                {"event": self.state.event_id, "options": {"tally": True}},
            )
        directory = self.cli.directory / "dkg-recovery"
        directory.mkdir()
        output = self.step(
            "export-election-event",
            "--election-event-id",
            self.state.event_id,
            "--bulletin-board",
            "--publications",
            "--output-dir",
            str(directory),
        )
        password = re.search(r"Export password: (\S+)", output)
        self.assertIsNotNone(password)
        archive = directory / "recovered.zip"
        self.decrypt_archive(
            directory / "election_event_export.ezip", archive, password.group(1)
        )
        with zipfile.ZipFile(archive) as exported:
            members = {name: exported.read(name) for name in exported.namelist()}
        (keys_name,) = [
            name for name in members if name.startswith("export_protocol_manager_keys")
        ]
        rows = list(csv.reader(io.StringIO(members[keys_name].decode())))
        self.assertEqual(sum(row[0].startswith("protocol:") for row in rows[1:]), 1)
        no_native_keys = io.StringIO()
        csv.writer(no_native_keys).writerows(
            [row for row in rows if not row[0].startswith("protocol:")]
        )
        wrong_native_key = io.StringIO()
        csv.writer(wrong_native_key).writerows(
            [
                (
                    [row[0], base64.b64encode(bytes(32)).decode()]
                    if row[0].startswith("protocol:")
                    else row
                )
                for row in rows
            ]
        )
        for label, reason in [
            ("missing-native-key", "Missing native protocol manager key"),
            (
                "missing-key-file",
                "Native protocol board import requires protocol manager keys",
            ),
            (
                "wrong-native-key",
                "protocol manager key does not match the archived configuration",
            ),
            (
                "missing-board-file",
                "has no Configuration message",
            ),
        ]:
            damaged = directory / (label + ".zip")
            with zipfile.ZipFile(damaged, "w") as target:
                for name, content in members.items():
                    if label == "missing-board-file" and name.startswith(
                        "export_bulletin_boards"
                    ):
                        continue
                    if name == keys_name:
                        if label == "missing-key-file":
                            continue
                        if label != "missing-board-file":
                            content = (
                                (
                                    wrong_native_key
                                    if label == "wrong-native-key"
                                    else no_native_keys
                                )
                                .getvalue()
                                .encode()
                            )
                    target.writestr(name, content)
            since = datetime.now(timezone.utc)
            with self.assertRaises(StepCliError):
                self.step("import-election", "--file-path", str(damaged), "--is-local")
            tasks = self.import_tasks(since)
            self.assertTrue(
                any(
                    task["execution_status"] == "FAILED" and reason in str(task["logs"])
                    for task in tasks
                ),
                tasks,
            )
        recovered_id = StepCli.last_id(
            self.step("import-election", "--file-path", str(archive), "--is-local")
        )
        recovered = self.admin.query(
            """query ($event: uuid!) {
          sequent_backend_keys_ceremony(where: {election_event_id: {_eq: $event}}) { id execution_status status }
          sequent_backend_protocol_board(where: {election_event_id: {_eq: $event}}) { parent_id keys_ceremony_id }
          sequent_backend_ballot_style(where: {election_event_id: {_eq: $event}}) { ballot_eml }
          sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event}}) { is_generated published_at }
        }""",
            {"event": recovered_id},
        )
        (ceremony,) = recovered["sequent_backend_keys_ceremony"]
        self.assertNotEqual(ceremony["id"], self.state.keys_ceremony_id)
        self.assertEqual(ceremony["execution_status"], "SUCCESS")
        self.assertEqual(ceremony["status"]["public_key"], self.state.public_key)
        self.assertEqual(
            recovered["sequent_backend_protocol_board"],
            [{"parent_id": None, "keys_ceremony_id": ceremony["id"]}],
        )
        self.assertTrue(
            all(
                row["is_generated"] and row["published_at"] is None
                for row in recovered["sequent_backend_ballot_publication"]
            )
        )
        for style in recovered["sequent_backend_ballot_style"]:
            key = json.loads(style["ballot_eml"])["public_key"]
            self.assertEqual(key["keys_ceremony_id"], ceremony["id"])
            self.assertEqual(
                key["configuration_id"], str(uuid.UUID(self.state.keys_ceremony_id).int)
            )

    def test_6_online_voting_rules(self):
        """Voters vote and revote while voting is open; the revote limit, a second area and closing refuse votes."""
        self.requires("journey 5")
        event_id = self.state.event_id
        self.state.accepted, self.state.rejected = [], 0
        a1, a2, a3 = self.state.voters["A"][:3]
        (b1,) = self.state.voters["B"][:1]
        (c1,) = self.state.voters["C"][:1]

        self.step(
            "update-event-voting-status",
            "--election-event-id",
            event_id,
            "--voting-status",
            "OPEN",
            "--voting-channel",
            "ONLINE",
        )
        statuses = self.event_rows(
            """query ($event: uuid!) {
              sequent_backend_election_event(where: {id: {_eq: $event}}) { status }
              sequent_backend_election(where: {election_event_id: {_eq: $event}}) { status }
            }"""
        )
        self.assertEqual(
            statuses["sequent_backend_election_event"][0]["status"]["voting_status"],
            "OPEN",
        )
        self.assertEqual(
            {
                e["status"]["voting_status"]
                for e in statuses["sequent_backend_election"]
            },
            {"OPEN"},
        )

        # A vote and a revote are accepted; a third vote exceeds the limit.
        token = self.state.portal.login(a1)
        receipt, errors = self.vote(a1, "Alice", token)
        self.assertIsNone(errors)
        self.assertEqual(
            (receipt["area_id"], receipt["election_event_id"]),
            (self.state.areas["A"], event_id),
        )
        self.assertIsNone(self.vote(a1, "Bob", token)[1])
        self.assert_rejected(
            self.vote(a1, "Carol", token)[1],
            "InsertFailedExceedsAllowedRevotes",
            "InsertFailedExceedsAllowedRevotes",
        )
        own = self.state.portal.status(token)["cast_votes"]
        self.assertEqual(len(own), fixtures.MAIN_ALLOWED_VOTES)

        # A voter who voted in area A cannot vote in the same election from area B.
        self.assertIsNone(self.vote(a2, "Alice")[1])
        user = self.keycloak.user(event_realm(event_id), a2)
        self.step(
            "update-voter",
            "--election-event-id",
            event_id,
            "--user-id",
            user["id"],
            "--area-id",
            self.state.areas["B"],
        )
        token = self.state.portal.login(a2)
        self.assertEqual(
            jwt_claims(token)["https://hasura.io/jwt/claims"]["x-hasura-area-id"],
            self.state.areas["B"],
        )
        self.assert_rejected(
            self.vote(a2, "Dave", token)[1],
            "CheckVotesInOtherAreasFailed",
            "The voter already voted in another area",
        )
        # The tally only counts voters in the area of their ballot; move a2 back.
        self.step(
            "update-voter",
            "--election-event-id",
            event_id,
            "--user-id",
            user["id"],
            "--area-id",
            self.state.areas["A"],
        )

        self.assertIsNone(self.vote(b1, "Erin")[1])
        self.state.c1_token = self.state.portal.login(c1)
        self.assertIsNone(self.vote(c1, "Frank", self.state.c1_token)[1])

        self.step(
            "update-event-voting-status",
            "--election-event-id",
            event_id,
            "--voting-status",
            "CLOSED",
            "--voting-channel",
            "ONLINE",
        )
        # Tokens carry whole seconds; observe a session newer than the close.
        self.state.closed_before = datetime.now(timezone.utc).timestamp()

        def session_after_close():
            token = self.state.portal.login(a3)
            return (
                token
                if jwt_claims(token)["auth_time"] > self.state.closed_before
                else None
            )

        token_after_close = wait_until(
            "a login strictly after closing",
            session_after_close,
            timeout=10,
            interval=0.2,
        )
        self.assert_rejected(
            self.vote(a3, "Carol", token_after_close)[1],
            "CheckStatusFailed",
            "Voting Status for voting_channel=ONLINE is CLOSED",
        )

        self.assertEqual(len(self.voter_votes(a1)), fixtures.MAIN_ALLOWED_VOTES)
        self.assertEqual(
            [(v["area_id"], v["status"]) for v in self.voter_votes(a2)],
            [(self.state.areas["A"], "valid")],
        )
        self.assertEqual(self.voter_votes(a3), [])
        self.wait_for_log(
            event_id,
            {
                "ElectionEventVotingPeriodOpen": 1,
                "ElectionEventVotingPeriodClose": 1,
                "CastVote": len(self.state.accepted),
                "CastVoteError": self.state.rejected,
            },
        )
        self.passed("journey 6")

    def test_6b_grace_period_admits_only_earlier_sessions(self):
        """In the grace period, a session opened before closing still votes; a newer one does not."""
        self.requires("journey 6")
        c1, c2 = self.state.voters["C"][:2]
        self.assertIsNone(self.vote(c1, "Grace", self.state.c1_token)[1])
        newer_token = self.state.portal.login(c2)
        self.assertGreater(
            jwt_claims(newer_token)["auth_time"], self.state.closed_before
        )
        errors = self.vote(c2, "Frank", newer_token)[1]
        self.assert_rejected(
            errors,
            "CheckStatusFailed",
            "Voting Status for voting_channel=ONLINE is CLOSED",
        )
        self.assertEqual(self.voter_votes(c2), [])

    def tally(self):
        """Run one electoral-results tally for the event and return its results event ID."""
        if getattr(self.state, "results_event_id", None):
            return self.state.results_event_id
        event_id = self.state.event_id
        tally_id = StepCli.last_id(
            self.step(
                "start-tally",
                "--election-event-id",
                event_id,
                "--tally-type",
                "ELECTORAL_RESULTS",
            )
        )

        def finished():
            (session,) = self.admin.query(
                "query ($id: uuid!) { sequent_backend_tally_session(where: {id: {_eq: $id}}) { execution_status } }",
                {"id": tally_id},
            )["sequent_backend_tally_session"]
            if session["execution_status"] in ("FAILED", "CANCELLED"):
                raise AssertionError(f"Tally {session['execution_status']}")
            return session["execution_status"] == "SUCCESS"

        wait_until("the electoral results tally", finished, timeout=900, interval=5)
        self.state.tally_session_id = tally_id
        executions = self.admin.query(
            """query ($id: uuid!) {
              sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $id}, results_event_id: {_is_null: false}},
                                                      order_by: {current_message_id: desc}, limit: 1) { results_event_id }
            }""",
            {"id": tally_id},
        )["sequent_backend_tally_session_execution"]
        self.assertEqual(len(executions), 1, "the tally stored no results")
        self.state.results_event_id = executions[0]["results_event_id"]
        return self.state.results_event_id

    def results(self, key):
        """(contest totals, candidate votes by name, area-contest candidate votes by name) for an area's contest."""
        data = self.admin.query(
            """query ($results: uuid!, $contest: uuid!, $area: uuid!) {
              sequent_backend_results_contest(where: {results_event_id: {_eq: $results}, contest_id: {_eq: $contest}}) { total_votes total_valid_votes }
              sequent_backend_results_contest_candidate(where: {results_event_id: {_eq: $results}, contest_id: {_eq: $contest}}) { candidate_id cast_votes }
              sequent_backend_results_area_contest_candidate(where: {results_event_id: {_eq: $results}, contest_id: {_eq: $contest}, area_id: {_eq: $area}}) { candidate_id cast_votes }
            }""",
            {
                "results": self.state.results_event_id,
                "contest": self.state.contests[key],
                "area": self.state.areas[key],
            },
        )
        names = {
            candidate_id: name
            for name, candidate_id in self.state.candidates[key].items()
        }
        (contest,) = data["sequent_backend_results_contest"]
        by_name = {
            names[r["candidate_id"]]: r["cast_votes"]
            for r in data["sequent_backend_results_contest_candidate"]
        }
        by_area = {
            names[r["candidate_id"]]: r["cast_votes"]
            for r in data["sequent_backend_results_area_contest_candidate"]
        }
        return contest, by_name, by_area

    def expected(self, key):
        """Votes per candidate from each voter's last accepted ballot in the area's contest."""
        final = {}
        for voter, area, contest, candidate in self.state.accepted:
            if contest == self.state.contests[key]:
                final[voter] = candidate
        counts = collections.Counter(final.values())
        return {name: counts[name] for name in fixtures.AREA[key].candidates}

    def test_7_tally_matches_cast_ballots(self):
        """After closing, the tally counts each voter's last accepted ballot, per contest and area."""
        self.requires("journey 6")
        self.tally()
        for key in ("A", "B"):
            expected = self.expected(key)
            contest, by_name, by_area = self.results(key)
            self.assertEqual(by_name, expected, f"Contest {key} results")
            self.assertEqual(by_area, expected, f"Contest {key} results in area {key}")
            self.assertEqual(contest["total_valid_votes"], sum(expected.values()))
            self.assertEqual(contest["total_votes"], sum(expected.values()))
        self.wait_for_log(self.state.event_id, {"TallyClose": 1})
        self.verify_public_transcripts(self.state.event_id)
        self.passed("journey 7")

    def test_7b_tally_counts_voters_listed_by_election_id(self):
        """Voters authorized by election ID have their accepted ballots counted."""
        self.requires("journey 6")
        self.tally()
        expected = self.expected("C")
        self.assertTrue(sum(expected.values()))
        contest, by_name, by_area = self.results("C")
        self.assertEqual(by_name, expected, "Contest C results")
        self.assertEqual(by_area, expected, "Contest C results in area C")
        self.assertEqual(contest["total_valid_votes"], sum(expected.values()))

    def test_8_native_archive_preserves_crypto_and_results(self):
        """Remapped archive recovery preserves signed messages, key domains and results."""
        self.requires("journey 7")
        query = """query ($event: uuid!) {
          sequent_backend_protocol_board(where: {election_event_id: {_eq: $event}}) { id name parent_id keys_ceremony_id manager_message }
          sequent_backend_keys_ceremony(where: {election_event_id: {_eq: $event}}) { id execution_status status }
          sequent_backend_ballot_style(where: {election_event_id: {_eq: $event}, deleted_at: {_is_null: true}}) { ballot_eml }
          sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event}, deleted_at: {_is_null: true}}) { id is_generated published_at annotations }
          sequent_backend_results_contest(where: {election_event_id: {_eq: $event}}) { total_votes total_valid_votes }
        }"""
        source = self.event_rows(query)
        source_boards = source["sequent_backend_protocol_board"]
        self.assertGreater(len(source_boards), 1, "expected both DKG and tally boards")

        def message_hashes(name):
            response = http_get(f"{B4_URL}/boards/{name}/messages")
            self.assertEqual(response.status, 200)
            hashes = collections.Counter()
            for message in response.json()["messages"]:
                self.assertEqual(message["version"], "2")
                if message.get("download_url"):
                    body = http_get(message["download_url"])
                    self.assertEqual(body.status, 200)
                    canonical = body.body
                else:
                    canonical = base64.b64decode(
                        message["content_type"]["message"], validate=True
                    )
                hashes[hashlib.sha256(canonical).hexdigest()] += 1
            self.assertTrue(
                hashes, "the recovered board must contain signed protocol messages"
            )
            return hashes

        original_messages = {
            board["manager_message"]: message_hashes(board["name"])
            for board in source_boards
        }
        archive_dir = self.cli.directory / "archive"
        archive_dir.mkdir()
        # The voters export names each participation column by the election's
        # external ID and refuses an election without one. The grace election
        # has none on purpose, so journeys 3 to 7b cover voters authorized by
        # election ID. While this export runs its external ID is its own ID:
        # authorization keys it by that same value, so its voters stay
        # authorized, and the native import remaps the two fields alike. (The
        # archived voters keep the source election ID, as they always have.)
        grace = self.state.elections["grace"]
        realm = event_realm(self.state.event_id)
        for voter in fixtures.census(self.tag, {"C": 2}):
            self.assertEqual(
                self.keycloak.user(realm, voter.username)["attributes"][
                    "authorized-election-ids"
                ],
                [grace],
            )
        self.set_election_external_id(grace, grace)
        try:
            external_ids = [
                election["external_id"]
                for election in self.event_rows(
                    """query ($event: uuid!) {
                      sequent_backend_election(where: {election_event_id: {_eq: $event}}) { external_id }
                    }"""
                )["sequent_backend_election"]
            ]
            self.assertEqual(
                sorted(external_ids), sorted([f"e2e-main-{self.tag}", grace])
            )
            output = self.step(
                "export-election-event",
                "--election-event-id",
                self.state.event_id,
                "--bulletin-board",
                "--activity-logs",
                "--publications",
                "--tally",
                "--include-voters",
                "--encrypted",
                "--output-dir",
                str(archive_dir),
            )
        finally:
            self.set_election_external_id(grace, None)
        password = re.search(r"Export password: (\S+)", output)
        self.assertIsNotNone(
            password, "encrypted native export must return its password"
        )
        encrypted = archive_dir / "election_event_export.ezip"
        self.assertTrue(encrypted.is_file())
        self.assertFalse(
            zipfile.is_zipfile(encrypted), "native manager keys must be encrypted"
        )
        archive = archive_dir / "recovered.zip"
        self.decrypt_archive(encrypted, archive, password.group(1))
        recovered_id = StepCli.last_id(
            self.step("import-election", "--file-path", str(archive), "--is-local")
        )
        self.assertNotEqual(recovered_id, self.state.event_id)
        recovered = self.admin.query(query, {"event": recovered_id})
        # The import remaps the grace election's external ID with its ID, so
        # authorization still keys it as it keys an election without one.
        rows = self.admin.query(
            """query ($event: uuid!) {
              sequent_backend_election(where: {election_event_id: {_eq: $event}}) { id external_id }
            }""",
            {"event": recovered_id},
        )["sequent_backend_election"]
        self.assertEqual(len(rows), 2, rows)
        recovered_elections = {row["external_id"]: row["id"] for row in rows}
        main_external_id = f"e2e-main-{self.tag}"
        self.assertIn(main_external_id, recovered_elections)
        (grace_external_id,) = set(recovered_elections) - {main_external_id}
        self.assertEqual(grace_external_id, recovered_elections[grace_external_id])
        self.assertNotEqual(grace_external_id, self.state.elections["grace"])
        recovered_boards = recovered["sequent_backend_protocol_board"]
        self.assertEqual(len(recovered_boards), len(source_boards))
        self.assertEqual(
            {b["manager_message"] for b in recovered_boards}, set(original_messages)
        )
        self.assertTrue(
            {b["name"] for b in source_boards}.isdisjoint(
                b["name"] for b in recovered_boards
            )
        )
        for board in recovered_boards:
            self.assertEqual(
                message_hashes(board["name"]),
                original_messages[board["manager_message"]],
            )
            if board["parent_id"]:
                self.assertIn(
                    board["parent_id"],
                    {b["id"] for b in recovered_boards if b["parent_id"] is None},
                )
        (ceremony,) = recovered["sequent_backend_keys_ceremony"]
        self.assertNotEqual(ceremony["id"], self.state.keys_ceremony_id)
        self.assertEqual(ceremony["execution_status"], "SUCCESS")
        self.assertEqual(ceremony["status"]["public_key"], self.state.public_key)
        self.assertEqual(
            {b["keys_ceremony_id"] for b in recovered_boards}, {ceremony["id"]}
        )
        styles = recovered["sequent_backend_ballot_style"]
        self.assertEqual(len(styles), len(fixtures.AREAS))
        for style in styles:
            public_key = json.loads(style["ballot_eml"])["public_key"]
            self.assertEqual(public_key["public_key"], self.state.public_key)
            self.assertEqual(public_key["keys_ceremony_id"], ceremony["id"])
            # Signed protocol domains survive platform UUID and board-name remapping.
            self.assertEqual(
                public_key["configuration_id"],
                str(uuid.UUID(self.state.keys_ceremony_id).int),
            )
        (original_publication,) = source["sequent_backend_ballot_publication"]
        (publication,) = recovered["sequent_backend_ballot_publication"]
        self.assertNotEqual(publication["id"], original_publication["id"])
        self.assertTrue(publication["is_generated"])
        # Import preserves verified key material and generated ballots, but
        # resets the live publication gate for the new event.
        self.assertTrue(original_publication["published_at"])
        self.assertIsNone(publication["published_at"])
        self.assertTrue(
            publication["annotations"]["ballot_files_v1"].startswith(
                f"tenant-{TENANT_ID}/event-{recovered_id}/publication-{publication['id']}/"
            )
        )
        expected = sorted(sum(self.expected(key).values()) for key in ("A", "B", "C"))
        results = recovered["sequent_backend_results_contest"]
        self.assertEqual(sorted(r["total_votes"] for r in results), expected)
        self.assertEqual(sorted(r["total_valid_votes"] for r in results), expected)
        self.state.encrypted_archive = encrypted
        self.state.archive_password = password.group(1)
        self.state.archive_board_count = len(source_boards)
        self.passed("journey 8")

    def test_9_encrypted_native_archive_import(self):
        """The authenticated import API decrypts and restores a complete native archive."""
        self.requires("journey 8")
        api = Hasura(token=self.admin_token())
        contents = self.state.encrypted_archive.read_bytes()
        upload = api.query(
            """mutation ($size: Int!) {
              get_upload_url(name: "native-recovery.ezip", media_type: "application/ezip",
                             size: $size, is_public: false, is_local: true) { url document_id }
            }""",
            {"size": len(contents)},
        )["get_upload_url"]
        response = Http().request(
            "PUT",
            upload["url"],
            data=contents,
            headers={"Content-Type": "application/ezip"},
        )
        self.assertEqual(response.status, 200)
        imported = api.query(
            """mutation ($tenant: String!, $document: String!, $password: String!) {
              import_election_event(tenant_id: $tenant, document_id: $document, password: $password) {
                id error problems task_execution { id }
              }
            }""",
            {
                "tenant": TENANT_ID,
                "document": upload["document_id"],
                "password": self.state.archive_password,
            },
        )["import_election_event"]
        self.assertIsNone(imported["error"], imported)
        self.assertTrue(imported["id"], imported)
        task_id = imported["task_execution"]["id"]

        def complete():
            task = self.admin.query(
                """query ($tenant: uuid!, $id: uuid!) {
                  sequent_backend_tasks_execution_by_pk(tenant_id: $tenant, id: $id) { execution_status logs }
                }""",
                {"tenant": TENANT_ID, "id": task_id},
            )["sequent_backend_tasks_execution_by_pk"]
            if task["execution_status"] in ("SUCCESS", "FAILED"):
                return task
            return None

        task = wait_until("encrypted native archive recovery", complete, timeout=180)
        self.assertEqual(task["execution_status"], "SUCCESS", task["logs"])
        recovered = self.admin.query(
            """query ($event: uuid!) {
              sequent_backend_protocol_board_aggregate(where: {election_event_id: {_eq: $event}}) { aggregate { count } }
              sequent_backend_keys_ceremony(where: {election_event_id: {_eq: $event}}) { execution_status status }
              sequent_backend_results_contest(where: {election_event_id: {_eq: $event}}) { total_votes total_valid_votes }
              sequent_backend_ballot_style(where: {election_event_id: {_eq: $event}, deleted_at: {_is_null: true}}) { ballot_eml }
              sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event}, deleted_at: {_is_null: true}}) { is_generated published_at }
            }""",
            {"event": imported["id"]},
        )
        self.assertNotEqual(imported["id"], self.state.event_id)
        # Key-bearing archives must initialize only after their keys are restored.
        self.assert_imported_monitoring_defaults(imported["id"])
        self.assertEqual(
            recovered["sequent_backend_protocol_board_aggregate"]["aggregate"]["count"],
            self.state.archive_board_count,
        )
        (ceremony,) = recovered["sequent_backend_keys_ceremony"]
        self.assertEqual(ceremony["execution_status"], "SUCCESS")
        self.assertEqual(ceremony["status"]["public_key"], self.state.public_key)
        self.assertEqual(
            len(recovered["sequent_backend_ballot_style"]), len(fixtures.AREAS)
        )
        (publication,) = recovered["sequent_backend_ballot_publication"]
        self.assertTrue(publication["is_generated"])
        # Encrypted API import applies the same publication reset as CLI import.
        self.assertIsNone(publication["published_at"])
        expected = sorted(sum(self.expected(key).values()) for key in ("A", "B", "C"))
        results = recovered["sequent_backend_results_contest"]
        self.assertEqual(sorted(r["total_votes"] for r in results), expected)
        self.assertEqual(sorted(r["total_valid_votes"] for r in results), expected)
        self.passed("journey 9")

    def test_a_combined_contest_weighted_voting(self):
        """Native combined ballots pass admission, weight batches and Velvet counting."""
        self.requires("journey 4")
        document = fixtures.election_event(
            ENV["VOTING_PORTAL_URL"], self.tag + "-combined"
        )
        document["election_event"]["presentation"].update(
            contest_encryption_policy="multiple-contests",
            weighted_voting_policy="voters-weighted-voting",
            batch_anonymity_policy="warn",
        )
        # Area A receives both main-election contests in one ciphertext.
        document["area_contests"].append(
            {
                "id": str(uuid.uuid4()),
                "area_id": document["areas"][0]["id"],
                "contest_id": document["contests"][1]["id"],
            }
        )
        event_id = self.import_event(document, "combined-weighted")
        voters = fixtures.census(self.tag + "-combined", {"A": 2})
        path = self.cli.directory / "combined-voters.csv"
        fixtures.write_census(
            path,
            voters,
            {"A": f"e2e-main-{self.tag}-combined"},
            weights={voter.username: weight for voter, weight in zip(voters, (3, 5))},
        )
        self.step(
            "import-voters",
            "--election-event-id",
            event_id,
            "--file-path",
            str(path),
            "--is-local",
        )
        ceremony = StepCli.last_id(
            self.step(
                "start-key-ceremony",
                "--election-event-id",
                event_id,
                "--threshold",
                "2",
                "--automatic",
            )
        )

        def keys_ready():
            (row,) = self.admin.query(
                "query ($id: uuid!) { sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) { execution_status } }",
                {"id": ceremony},
            )["sequent_backend_keys_ceremony"]
            self.assertNotIn(row["execution_status"], ("FAILED", "CANCELLED"))
            return row["execution_status"] == "SUCCESS"

        wait_until("combined ballot native keys", keys_ready, timeout=600)
        self.step("publish", "--election-event-id", event_id)
        self.step(
            "update-event-voting-status",
            "--election-event-id",
            event_id,
            "--voting-status",
            "OPEN",
            "--voting-channel",
            "ONLINE",
        )
        portal = Portal(event_id, self.cli)
        for index, voter in enumerate(voters):
            token = portal.login(voter.username)
            (file,) = portal.status(token)["get_ballot_files_urls"]["files"]
            style, _ = portal.ballot_style(file)
            self.assertEqual(len(style["contests"]), 2)
            self.assertEqual(
                style["election_event_presentation"]["contest_encryption_policy"],
                "multiple-contests",
            )
            self.assertEqual(
                style["public_key"]["configuration_id"], str(uuid.UUID(ceremony).int)
            )
            selections = {
                contest["id"]: (
                    ("Alice", "Bob")[index]
                    if any(
                        candidate_name(candidate) == "Alice"
                        for candidate in contest["candidates"]
                    )
                    else ("Dave", "Erin")[index]
                )
                for contest in style["contests"]
            }
            ballot = portal.encrypt(style, selections)
            content = json.loads(ballot["content"])
            self.assertIsInstance(content["contests"], str)
            if index == 0:
                malformed = copy.deepcopy(ballot)
                broken = copy.deepcopy(content)
                broken["contests"] = base64.b64encode(
                    base64.b64decode(broken["contests"])[:-1]
                ).decode()
                malformed["content"] = json.dumps(broken)
                receipt, errors = portal.cast(token, malformed)
                self.assertIsNone(receipt)
                self.assertEqual(
                    [e["extensions"]["code"] for e in errors],
                    ["DeserializeContestsFailed"],
                )
                # Keep the published envelope but substitute a valid native
                # ciphertext encrypted under another configuration domain.
                foreign_style = copy.deepcopy(style)
                foreign_style["public_key"]["configuration_id"] = str(
                    int(style["public_key"]["configuration_id"]) + 1
                )
                foreign = portal.encrypt(foreign_style, selections)
                substituted = copy.deepcopy(ballot)
                other_content = copy.deepcopy(content)
                other_content["contests"] = json.loads(foreign["content"])["contests"]
                substituted["content"] = json.dumps(other_content)
                receipt, errors = portal.cast(token, substituted)
                self.assertIsNone(receipt)
                self.assertEqual(
                    [e["extensions"]["code"] for e in errors], ["PokValidationFailed"]
                )
                self.assertEqual(portal.status(token)["cast_votes"], [])
            receipt, errors = portal.cast(token, ballot)
            self.assertIsNone(errors)
            self.assertEqual(receipt["ballot_id"], ballot["ballotId"])
        self.step(
            "update-event-voting-status",
            "--election-event-id",
            event_id,
            "--voting-status",
            "CLOSED",
            "--voting-channel",
            "ONLINE",
        )
        previous = self.state
        self.state = State()
        self.state.event_id = event_id
        try:
            results_id = self.tally()
        finally:
            self.state = previous
        results = self.admin.query(
            """query ($results: uuid!, $event: uuid!) {
              sequent_backend_results_contest(where: {results_event_id: {_eq: $results}}) { contest_id total_votes total_valid_votes }
              sequent_backend_results_contest_candidate(where: {results_event_id: {_eq: $results}}) { contest_id candidate_id cast_votes }
              sequent_backend_candidate(where: {election_event_id: {_eq: $event}}) { id contest_id presentation }
            }""",
            {"results": results_id, "event": event_id},
        )
        active_contests = {contest["id"] for contest in style["contests"]}
        counted = [
            r
            for r in results["sequent_backend_results_contest"]
            if r["contest_id"] in active_contests
        ]
        self.assertEqual(len(counted), 2)
        self.assertEqual(
            [(r["total_votes"], r["total_valid_votes"]) for r in counted],
            [(8, 8), (8, 8)],
        )
        names = {
            c["id"]: fixtures.display_name(c)
            for c in results["sequent_backend_candidate"]
        }
        by_name = {
            names[r["candidate_id"]]: r["cast_votes"]
            for r in results["sequent_backend_results_contest_candidate"]
            if r["contest_id"] in active_contests
        }
        self.assertEqual(
            by_name, {"Alice": 3, "Bob": 5, "Carol": 0, "Dave": 3, "Erin": 5}
        )
        self.verify_public_transcripts(event_id)

    def test_b_manual_key_ceremony_and_tally(self):
        """Each trustee proves local custody before publication and a manual tally."""
        document = fixtures.election_event(
            ENV["VOTING_PORTAL_URL"], self.tag + "-manual"
        )
        document["election_event"]["presentation"].update(
            ceremonies_policy="manual-ceremonies", batch_anonymity_policy="warn"
        )
        event_id = self.import_event(document, "manual-custody")
        ceremony_id = StepCli.last_id(
            self.step(
                "start-key-ceremony",
                "--election-event-id",
                event_id,
                "--threshold",
                "2",
            )
        )

        def ceremony():
            (row,) = self.admin.query(
                "query ($id: uuid!) { sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) { execution_status settings status } }",
                {"id": ceremony_id},
            )["sequent_backend_keys_ceremony"]
            self.assertNotIn(row["execution_status"], ("FAILED", "CANCELLED"), row)
            return row

        def generated():
            row = ceremony()
            return row if row["status"].get("public_key_hash") else None

        # Optional real-browser participants use the same journey and independent
        # vote/result oracle. The owned native daemons must be stopped by the runner.
        browser_url = ENV.get("STEP_E2E_BROWSER_TRUSTEES_URL")
        server_browser_url = ENV.get("STEP_E2E_SERVER_CUSTODY_BROWSER_URL")

        def server_browser_call(operation, name, tally_id=None):
            return self.custody_browser_call(
                server_browser_url, operation, name, event_id, ceremony_id, tally_id
            )

        if server_browser_url:
            self.allow_custody_browser(server_browser_url)

        def browser_call(operation, **body):
            response = Http().post(browser_url + operation, json_body=body)
            self.assertEqual(response.status, 200, response.body.decode())
            return response.json()

        if browser_url:
            for name in bootstrap.TRUSTEES:
                tokens = self.keycloak.password_grant(
                    TENANT_REALM,
                    "api-key-client",
                    name,
                    ENV[f"{name.upper()}_PASSWORD"],
                    ENV["API_KEY_CLIENT_SECRET"],
                )
                browser_call(
                    "/start",
                    name=name,
                    # The controller serves the board as a same-origin /b4.
                    keys=(ROOT / f"packages/trustee/dev/{name}.toml").read_text(),
                    platform=ENV["HASURA_ENDPOINT"],
                    token=tokens["access_token"],
                    auth={
                        "endpoint": f"{ENV['KEYCLOAK_URL'].rstrip('/')}/realms/{TENANT_REALM}/protocol/openid-connect/token",
                        "clientSecret": ENV["API_KEY_CLIENT_SECRET"],
                        "refreshToken": tokens["refresh_token"],
                    },
                )

        ready = wait_until(
            "manual native joint key verification", generated, timeout=600
        )
        self.assertEqual(ready["execution_status"], "IN_PROGRESS")
        self.assertEqual(ready["settings"]["policy"], "manual-ceremonies")
        self.assertEqual(
            {t["status"] for t in ready["status"]["trustees"]}, {"KEY_GENERATED"}
        )
        with self.assertRaisesRegex(
            StepCliError, "must complete before ballot publication"
        ):
            self.step("publish", "--election-event-id", event_id)
        publications = self.admin.query(
            "query ($event: uuid!) { sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event}}) { published_at } }",
            {"event": event_id},
        )["sequent_backend_ballot_publication"]
        self.assertTrue(publications)
        self.assertTrue(all(p["published_at"] is None for p in publications))
        joint_key = ready["status"]["public_key"]
        trustee_clients = {}
        requests = {}
        apis = {}
        for name in bootstrap.TRUSTEES:
            cli = StepCli()
            cli.step(
                "config",
                "--tenant-id",
                TENANT_ID,
                "--endpoint-url",
                ENV["HASURA_ENDPOINT"],
                "--keycloak-url",
                ENV["KEYCLOAK_URL"],
                "--keycloak-user",
                name,
                "--keycloak-password",
                ENV[f"{name.upper()}_PASSWORD"],
                "--keycloak-client-id",
                "api-key-client",
                "--keycloak-client-secret",
                ENV["API_KEY_CLIENT_SECRET"],
            )
            trustee_clients[name] = cli
            token = self.keycloak.password_grant(
                TENANT_REALM,
                "api-key-client",
                name,
                ENV[f"{name.upper()}_PASSWORD"],
                ENV["API_KEY_CLIENT_SECRET"],
            )["access_token"]
            self.assertEqual(jwt_claims(token)["trustee"], name)
            apis[name] = Hasura(token=token, role="trustee-ceremony")
            request = apis[name].query(
                """mutation ($event: String!, $ceremony: String!) {
                  get_custody_request(object: {election_event_id: $event, keys_ceremony_id: $ceremony}) { custody_request_json }
                }""",
                {"event": event_id, "ceremony": ceremony_id},
            )["get_custody_request"]["custody_request_json"]
            requests[name] = request
            self.assertEqual(
                json.loads(request),
                {
                    "tenant_id": TENANT_ID,
                    "election_event_id": event_id,
                    "keys_ceremony_id": ceremony_id,
                    "tally_session_id": None,
                    "trustee_name": name,
                    **bootstrap.trustee_public_keys(name),
                },
            )

        request_query = """mutation ($input: jsonb!) {
          request_server_custody(object: $input)
        }"""
        if not browser_url:
            # The human uploads the saved public file; no trustee-host command
            # produces a proof, and another trustee's file must be refused.
            with self.assertRaisesRegex(GraphQLError, "does not match this trustee"):
                apis["trustee1"].query(
                    request_query,
                    {
                        "input": {
                            "election_event_id": event_id,
                            "keys_ceremony_id": ceremony_id,
                            "custody_request_json": requests["trustee2"],
                        }
                    },
                )

        def attest(name, request):
            scoped = json.loads(request)
            tally_id = scoped["tally_session_id"]
            target = (
                {"tally_session_id": tally_id}
                if tally_id
                else {"keys_ceremony_id": ceremony_id}
            )
            saved_file = requests[name]
            saved_path = trustee_clients[name].directory / "custody-request.json"
            saved_path.write_text(saved_file)
            input = {
                "election_event_id": event_id,
                **target,
                "custody_request_json": saved_path.read_text(),
                "retry_policy": "KEEP",
            }

            def ready_proof():
                reply = apis[name].query(request_query, {"input": input})[
                    "request_server_custody"
                ]
                self.assertIn(reply["status"], ("PENDING", "READY"), reply)
                return (
                    reply.get("custody_proof_json")
                    if reply["status"] == "READY"
                    else None
                )

            proof = wait_until(
                f"{name}'s queued custody proof", ready_proof, timeout=120
            )
            self.assertEqual(saved_path.read_text(), saved_file)
            self.assertEqual(json.loads(proof)["request"], scoped)
            updates = apis[name].query("query { trustee_event_updates }")[
                "trustee_event_updates"
            ]
            self.assertFalse(
                any(action.get("request") == scoped for action in updates["actions"])
            )
            return proof

        check_query = """mutation ($event: String!, $ceremony: String!, $proof: String!) {
          confirm_key_custody(object: {election_event_id: $event, keys_ceremony_id: $ceremony,
                                    custody_proof_json: $proof}) { is_valid }
        }"""
        # A valid proof from the other trustee must not complete this trustee's step.
        wrong = apis["trustee1"].query(
            check_query,
            {
                "event": event_id,
                "ceremony": ceremony_id,
                "proof": attest("trustee2", requests["trustee2"]),
            },
        )["confirm_key_custody"]
        self.assertFalse(wrong["is_valid"])
        self.assertEqual(
            {t["status"] for t in ceremony()["status"]["trustees"]},
            {"CUSTODY_REQUEST_RETRIEVED"},
        )
        for index, name in enumerate(bootstrap.TRUSTEES):
            # Server proof production is independently exercised above and
            # leaves custody awaiting this explicit human approval.
            before = ceremony()
            self.assertEqual(
                next(
                    t["status"]
                    for t in before["status"]["trustees"]
                    if t["name"] == name
                ),
                "CUSTODY_REQUEST_RETRIEVED",
            )
            if server_browser_url:
                browser_result = server_browser_call("/key-custody", name)
                self.assertEqual(browser_result["file"], requests[name])
                self.assertEqual(
                    json.loads(browser_result["proof"])["request"],
                    json.loads(requests[name]),
                )
            else:
                proof = attest(name, requests[name])
                self.assertTrue(
                    apis[name].query(
                        check_query,
                        {
                            "event": event_id,
                            "ceremony": ceremony_id,
                            "proof": proof,
                        },
                    )["confirm_key_custody"]["is_valid"]
                )
            row = ceremony()
            self.assertEqual(
                row["execution_status"], "IN_PROGRESS" if index == 0 else "SUCCESS"
            )
            self.assertEqual(row["status"]["public_key"], joint_key)
        if browser_url:
            # Browser-generated proofs are accepted by the actual custody endpoint.
            for name in bootstrap.TRUSTEES:
                result = apis[name].query(
                    check_query,
                    {
                        "event": event_id,
                        "ceremony": ceremony_id,
                        "proof": browser_call(
                            "/attest", name=name, request=requests[name]
                        )["proof"],
                    },
                )["confirm_key_custody"]
                self.assertTrue(result["is_valid"])
            # Resume one identity from IndexedDB; restore the other in a completely
            # fresh browser, preserving the DKG commitments used by tally union.
            self.assertGreater(browser_call("/restart", name="trustee1")["stores"], 0)
            self.assertTrue(
                browser_call("/restore-in-new-browser", name="trustee2")["restored"]
            )

        # Rechecking uses the saved public request and cannot downgrade custody.
        self.assertTrue(
            apis["trustee1"].query(
                check_query,
                {
                    "event": event_id,
                    "ceremony": ceremony_id,
                    "proof": attest("trustee1", requests["trustee1"]),
                },
            )["confirm_key_custody"]["is_valid"]
        )
        self.assertEqual(
            {t["status"] for t in ceremony()["status"]["trustees"]},
            {"CUSTODY_CONFIRMED"},
        )

        voters = fixtures.census(self.tag + "-manual", {"A": 1})
        path = self.cli.directory / "manual-voters.csv"
        fixtures.write_census(path, voters, {"A": f"e2e-main-{self.tag}-manual"})
        self.step(
            "import-voters",
            "--election-event-id",
            event_id,
            "--file-path",
            str(path),
            "--is-local",
        )
        self.step("publish", "--election-event-id", event_id)
        self.step(
            "update-event-voting-status",
            "--election-event-id",
            event_id,
            "--voting-status",
            "OPEN",
            "--voting-channel",
            "ONLINE",
        )
        portal = Portal(event_id, self.cli)
        token = portal.login(voters[0].username)
        (file,) = portal.status(token)["get_ballot_files_urls"]["files"]
        style, _ = portal.ballot_style(file)
        self.assertEqual(style["public_key"]["public_key"], joint_key)
        self.assertEqual(
            style["public_key"]["configuration_id"], str(uuid.UUID(ceremony_id).int)
        )
        ballot = portal.encrypt(style, "Alice")
        locate_query = """query ($event: uuid!, $election: uuid!, $ballot: String!) {
          locate_ballot(election_event_id: $event, election_id: $election, ballot_id: $ballot) {
            status ballot_id content
          }
        }"""
        locate_variables = {
            "event": event_id,
            "election": ballot["electionId"],
            "ballot": ballot["ballotId"],
        }
        voter_api = Hasura(token=token)
        self.assertEqual(
            voter_api.query(locate_query, locate_variables)["locate_ballot"]["status"],
            "not-found",
        )
        receipt, errors = portal.cast(token, ballot)
        self.assertIsNone(errors)
        self.assertEqual(receipt["ballot_id"], ballot["ballotId"])
        located = voter_api.query(locate_query, locate_variables)["locate_ballot"]
        self.assertEqual(located["status"], "found")
        self.assertEqual(located["ballot_id"], ballot["ballotId"])
        self.assertEqual(json.loads(located["content"]), json.loads(ballot["content"]))
        self.step(
            "update-event-voting-status",
            "--election-event-id",
            event_id,
            "--voting-status",
            "CLOSED",
            "--voting-channel",
            "ONLINE",
        )
        tally_id = StepCli.last_id(
            self.step(
                "start-tally",
                "--election-event-id",
                event_id,
                "--tally-type",
                "ELECTORAL_RESULTS",
            )
        )
        for name in bootstrap.TRUSTEES:
            request = json.loads(requests[name])
            request["tally_session_id"] = tally_id
            proof = attest(name, json.dumps(request))
            if not browser_url:
                executions = self.admin.query(
                    "query($tally: uuid!) { sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $tally}}, order_by: {created_at: desc}, limit: 1) { status } }",
                    {"tally": tally_id},
                )["sequent_backend_tally_session_execution"]
                self.assertEqual(
                    next(
                        t["status"]
                        for t in executions[0]["status"]["trustees"]
                        if t["name"] == name
                    ),
                    "WAITING",
                )
                # A key-ceremony proof cannot authorize this tally.
                replay = apis[name].query(
                    """mutation($event: String!, $tally: String!, $proof: String!) {
                  authorize_tally_custody(object: {election_event_id: $event, tally_session_id: $tally,
                    custody_proof_json: $proof}) { is_valid }
                }""",
                    {
                        "event": event_id,
                        "tally": tally_id,
                        "proof": attest(name, requests[name]),
                    },
                )
                self.assertFalse(replay["authorize_tally_custody"]["is_valid"])
            if server_browser_url:
                browser_result = server_browser_call("/tally-custody", name, tally_id)
                self.assertEqual(browser_result["file"], requests[name])
                self.assertEqual(browser_result["proof"], proof)
            else:
                result = apis[name].query(
                    """mutation ($event: String!, $tally: String!, $proof: String!) {
                      authorize_tally_custody(object: {election_event_id: $event, tally_session_id: $tally,
                        custody_proof_json: $proof}) { is_valid }
                    }""",
                    {"event": event_id, "tally": tally_id, "proof": proof},
                )["authorize_tally_custody"]
                self.assertTrue(result["is_valid"])

        self.step(
            "update-tally",
            "--election-event-id",
            event_id,
            "--tally-id",
            tally_id,
            "--status",
            "IN_PROGRESS",
        )

        def tallied():
            (row,) = self.admin.query(
                "query ($id: uuid!) { sequent_backend_tally_session(where: {id: {_eq: $id}}) { execution_status } }",
                {"id": tally_id},
            )["sequent_backend_tally_session"]
            if row["execution_status"] in ("FAILED", "CANCELLED"):
                row["executions"] = self.admin.query(
                    "query($tally: uuid!) { sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $tally}}, order_by: {created_at: desc}, limit: 1) { status } }",
                    {"tally": tally_id},
                )["sequent_backend_tally_session_execution"]
            self.assertNotIn(row["execution_status"], ("FAILED", "CANCELLED"), row)
            return row["execution_status"] == "SUCCESS"

        wait_until("manual native tally", tallied, timeout=900)
        counted = self.admin.query(
            """query ($event: uuid!, $contest: uuid!) {
              sequent_backend_results_contest(where: {election_event_id: {_eq: $event}, contest_id: {_eq: $contest}}) { total_votes total_valid_votes }
              sequent_backend_results_contest_candidate(where: {election_event_id: {_eq: $event}, contest_id: {_eq: $contest}}) { candidate_id cast_votes }
            }""",
            {"event": event_id, "contest": style["contests"][0]["id"]},
        )
        self.assertEqual(
            counted["sequent_backend_results_contest"],
            [{"total_votes": 1, "total_valid_votes": 1}],
        )
        alice = next(
            c["id"]
            for c in style["contests"][0]["candidates"]
            if candidate_name(c) == "Alice"
        )
        self.assertEqual(
            next(
                r["cast_votes"]
                for r in counted["sequent_backend_results_contest_candidate"]
                if r["candidate_id"] == alice
            ),
            1,
        )
        if browser_url:
            health = Http().get(browser_url + "/health").json()
            self.assertEqual(health["failures"], [])
            for name in bootstrap.TRUSTEES:
                status = browser_call("/status", name=name)
                self.assertGreater(status["cycles"], 0)
                self.assertTrue(
                    any(board.startswith("tally_") for board in status["boards"])
                )
        if server_browser_url:
            health = Http().get(server_browser_url + "/health").json()
            self.assertEqual(health["failures"], [])
            self.assertEqual(sorted(health["clients"]), sorted(bootstrap.TRUSTEES))
        cast_content = json.loads(ballot["content"])
        self.verify_public_transcripts(event_id, cast_content["contests"])
        # Import creates a fresh event scope while preserving the signed DKG domain.
        # The original saved file requests a proof bound to the copied event.
        archive_dir = self.cli.directory / "manual-recovery"
        archive_dir.mkdir()
        output = self.step(
            "export-election-event",
            "--election-event-id",
            event_id,
            "--bulletin-board",
            "--publications",
            "--tally",
            "--output-dir",
            str(archive_dir),
        )
        password = re.search(r"Export password: (\S+)", output)
        self.assertIsNotNone(password)
        archive = archive_dir / "recovered.zip"
        self.decrypt_archive(
            archive_dir / "election_event_export.ezip", archive, password.group(1)
        )
        original_event, original_ceremony = event_id, ceremony_id
        event_id = StepCli.last_id(
            self.step("import-election", "--file-path", str(archive), "--is-local")
        )
        (restored,) = self.admin.query(
            "query($event: uuid!) { sequent_backend_keys_ceremony(where: {election_event_id: {_eq: $event}}) { id execution_status status } }",
            {"event": event_id},
        )["sequent_backend_keys_ceremony"]
        ceremony_id = restored["id"]
        self.assertNotEqual(event_id, original_event)
        self.assertNotEqual(ceremony_id, original_ceremony)
        self.assertEqual(restored["execution_status"], "SUCCESS")
        self.assertEqual(restored["status"]["public_key"], joint_key)
        # The copy has a fresh ballot box. Import a fresh census rather than
        # implicitly opting into export of private voter login attributes.
        self.step(
            "import-voters",
            "--election-event-id",
            event_id,
            "--file-path",
            str(path),
            "--is-local",
        )
        self.step("publish", "--election-event-id", event_id)
        self.step(
            "update-event-voting-status",
            "--election-event-id",
            event_id,
            "--voting-status",
            "OPEN",
            "--voting-channel",
            "ONLINE",
        )
        portal = Portal(event_id, self.cli)
        token = portal.login(voters[0].username)
        (file,) = portal.status(token)["get_ballot_files_urls"]["files"]
        style, _ = portal.ballot_style(file)
        self.assertEqual(
            style["public_key"]["configuration_id"],
            str(uuid.UUID(original_ceremony).int),
        )
        ballot = portal.encrypt(style, "Alice")
        self.assertIsNone(portal.cast(token, ballot)[1])
        self.step(
            "update-event-voting-status",
            "--election-event-id",
            event_id,
            "--voting-status",
            "CLOSED",
            "--voting-channel",
            "ONLINE",
        )
        tally_id = StepCli.last_id(
            self.step(
                "start-tally",
                "--election-event-id",
                event_id,
                "--tally-type",
                "ELECTORAL_RESULTS",
            )
        )
        download_query = """mutation($event: String!, $keys: String!, $tally: String!) {
          get_custody_request(object: {election_event_id: $event, keys_ceremony_id: $keys,
                                      tally_session_id: $tally}) { custody_request_json }
        }"""
        for name in bootstrap.TRUSTEES:
            fresh = apis[name].query(
                download_query,
                {"event": event_id, "keys": ceremony_id, "tally": tally_id},
            )["get_custody_request"]["custody_request_json"]
            scope = json.loads(fresh)
            self.assertEqual(scope["election_event_id"], event_id)
            self.assertEqual(scope["keys_ceremony_id"], ceremony_id)
            self.assertIsNone(scope["tally_session_id"])
            if server_browser_url:
                result = server_browser_call("/recover-tally-custody", name, tally_id)
                self.assertEqual(result["file"], requests[name])
            else:
                scope["tally_session_id"] = tally_id
                proof = attest(name, json.dumps(scope))
                self.assertTrue(
                    apis[name].query(
                        """mutation($event: String!, $tally: String!, $proof: String!) {
                      authorize_tally_custody(object: {election_event_id: $event,
                        tally_session_id: $tally, custody_proof_json: $proof}) { is_valid }
                    }""",
                        {"event": event_id, "tally": tally_id, "proof": proof},
                    )["authorize_tally_custody"]["is_valid"]
                )
        self.step(
            "update-tally",
            "--election-event-id",
            event_id,
            "--tally-id",
            tally_id,
            "--status",
            "IN_PROGRESS",
        )
        wait_until("imported manual event tally", tallied, timeout=900)
        (execution,) = self.admin.query(
            "query($tally: uuid!) { sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $tally}, results_event_id: {_is_null: false}}, order_by: {created_at: desc}, limit: 1) { results_event_id } }",
            {"tally": tally_id},
        )["sequent_backend_tally_session_execution"]
        totals = self.admin.query(
            "query($results: uuid!) { sequent_backend_results_contest(where: {results_event_id: {_eq: $results}}) { total_votes total_valid_votes } }",
            {"results": execution["results_event_id"]},
        )["sequent_backend_results_contest"]
        self.assertIn({"total_votes": 1, "total_valid_votes": 1}, totals)
        alice = next(
            c["id"]
            for c in style["contests"][0]["candidates"]
            if candidate_name(c) == "Alice"
        )
        counts = self.admin.query(
            "query($results: uuid!, $candidate: uuid!) { sequent_backend_results_contest_candidate(where: {results_event_id: {_eq: $results}, candidate_id: {_eq: $candidate}}) { cast_votes } }",
            {"results": execution["results_event_id"], "candidate": alice},
        )
        self.assertEqual(
            counts["sequent_backend_results_contest_candidate"], [{"cast_votes": 1}]
        )
        self.verify_public_transcripts(
            event_id,
            json.loads(ballot["content"])["contests"],
            tally_session_id=tally_id,
        )
        self.passed("manual ceremony")

    def test_c_trustee_graphql_board_api(self):
        """The public API scopes board discovery and acknowledges authorized halts."""
        document = fixtures.election_event(
            ENV["VOTING_PORTAL_URL"], self.tag + "-graphql-halt"
        )
        document["election_event"]["presentation"].update(
            ceremonies_policy="manual-ceremonies", batch_anonymity_policy="warn"
        )
        event_id = self.import_event(document, "graphql-halt")
        ceremony_id = StepCli.last_id(
            self.step(
                "start-key-ceremony",
                "--election-event-id",
                event_id,
                "--threshold",
                "2",
            )
        )
        token = self.keycloak.password_grant(
            TENANT_REALM,
            "api-key-client",
            "trustee1",
            ENV["TRUSTEE1_PASSWORD"],
            ENV["API_KEY_CLIENT_SECRET"],
        )["access_token"]
        api = Hasura(token=token, role="trustee-ceremony")
        listing = "query { list_trustee_boards { boards { name kind parent } } }"
        board_rows = wait_until(
            "the GraphQL halt fixture's DKG board",
            lambda: self.admin.query(
                "query($id: uuid!) { sequent_backend_protocol_board(where: {keys_ceremony_id: {_eq: $id}, parent_id: {_is_null: true}}) { name } }",
                {"id": ceremony_id},
            )["sequent_backend_protocol_board"],
            timeout=120,
        )
        name = board_rows[0]["name"]
        expected_board = {"name": name, "kind": "DKG", "parent": None}

        def available_boards():
            boards = api.query(listing)["list_trustee_boards"]["boards"]
            return boards if expected_board in boards else None

        # The board row is committed before asynchronous ceremony initialization
        # makes it available to its assigned trustees.
        boards = wait_until(
            "the GraphQL halt fixture's assigned trustee board",
            available_boards,
            timeout=120,
        )
        self.assertIn(expected_board, boards)
        # Probe the deployed forward with real Keycloak tokens as well as
        # running the protocol through it. Initiating an upload does not
        # publish a message or disturb the ceremony's signed transcript.
        messages_url = f"http://harvest:8400/b4/boards/{name}/messages"
        origin = {"Origin": "https://unlisted.example.invalid"}
        public = Http().get(messages_url + "?last_id=0&limit=5", headers=origin)
        self.assertEqual(public.status, 200, public.text)
        self.assertNotIn(
            "access-control-allow-origin", {h.lower() for h in public.headers}
        )
        for authorization, expected in (
            ({}, 401),
            ({"Authorization": "Bearer invalid"}, 401),
            ({"Authorization": f"Bearer {bootstrap.admin_token(self.keycloak)}"}, 401),
            ({"Authorization": f"Bearer {token}"}, 200),
        ):
            response = Http().post(
                messages_url + "/initiate",
                json_body={"size": 1},
                headers={**origin, **authorization},
            )
            self.assertEqual(response.status, expected, response.text)
            self.assertNotIn(
                "access-control-allow-origin",
                {h.lower() for h in response.headers},
            )
            if expected == 200:
                uuid.UUID(response.json()["message_id"])
        confirm = Http().post(
            f"{messages_url}/{uuid.uuid4()}/confirm",
            json_body={"data": None, "version": "0.6"},
        )
        self.assertEqual(confirm.status, 401, confirm.text)
        updates = api.query("query { trustee_event_updates }")["trustee_event_updates"]
        self.assertIn(expected_board, updates["boards"])
        self.assertEqual(updates["actions"], [])

        anonymous = Http().post(
            ENV["HASURA_ENDPOINT"],
            json_body={"query": listing},
            headers={"x-hasura-role": "trustee-ceremony"},
        )
        self.assertTrue(anonymous.json().get("errors"))
        self.assertTrue(
            Hasura(token=token, role="trustee-read").execute(listing).get("errors")
        )
        self.assertTrue(
            api.execute(
                'query { list_trustee_boards(trustee_name: "trustee2") { boards { name } } }'
            ).get("errors")
        )
        mutation = "mutation($report: jsonb!) { report_trustee_board(report: $report) { accepted } }"
        report = {
            "board": "dkg_" + uuid.uuid4().hex,
            "kind": "HALTED",
            "detail": "E2E halt report",
        }
        self.assertTrue(api.execute(mutation, {"report": report}).get("errors"))
        report["board"] = name
        self.assertEqual(
            api.query(mutation, {"report": report}),
            {"report_trustee_board": {"accepted": True}},
        )
        (ceremony,) = self.admin.query(
            "query($id: uuid!) { sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) { execution_status status } }",
            {"id": ceremony_id},
        )["sequent_backend_keys_ceremony"]
        self.assertEqual(ceremony["execution_status"], "FAILED")
        if ENV.get("STEP_E2E_BROWSER_TRUSTEES_URL"):
            health = Http().get(ENV["STEP_E2E_BROWSER_TRUSTEES_URL"] + "/health").json()
            self.assertEqual(health["failures"], [])
        self.passed("trustee GraphQL API")

    # ER transmission for manual receipt (VOTE-TRANSMISSION, T2 to T7)

    def grant_sbei_role(self, username):
        """Give an account the SBEI's signing role, which no group carries."""
        user = self.keycloak.user(TENANT_REALM, username)
        role = self.keycloak.admin("GET", f"{TENANT_REALM}/roles/miru-sign")
        self.keycloak.admin(
            "POST",
            f"{TENANT_REALM}/users/{user['id']}/role-mappings/realm",
            [role],
            expect=(204,),
        )

    def sbei_account(self):
        """A second signer for the Post: an administrator of the tenant, as an SBEI is."""
        username = f"sbei-{self.tag}"
        password = username
        self.keycloak.admin(
            "POST",
            f"{TENANT_REALM}/users",
            {
                "username": username,
                "enabled": True,
                "email": f"{username}@example.invalid",
                "emailVerified": True,
                "firstName": "Jose",
                "lastName": "Dela Cruz",
                "attributes": {"tenant-id": [TENANT_ID]},
                "groups": ["/admin"],
            },
            expect=(201,),
        )
        bootstrap.set_password(self.keycloak, username, password)
        bootstrap.enroll_mfa(self.keycloak, username, password)
        self.grant_sbei_role(username)
        token = self.keycloak.password_grant(
            TENANT_REALM,
            "api-key-client",
            username,
            password,
            ENV["API_KEY_CLIENT_SECRET"],
        )["access_token"]
        return username, token

    def transmission_package(self):
        (session,) = self.admin.query(
            "query ($id: uuid!) { sequent_backend_tally_session(where: {id: {_eq: $id}}) { annotations } }",
            {"id": self.state.tally_session_id},
        )["sequent_backend_tally_session"]
        packages = json.loads(
            (session["annotations"] or {}).get(transmission.TALLY_SESSION_DATA) or "[]"
        )
        return next(
            (
                package
                for package in packages
                if package["election_id"] == self.state.elections["main"]
                and package["area_id"] == self.state.areas["A"]
            ),
            None,
        )

    def transmission_ids(self, with_event=True):
        ids = {
            "election": self.state.elections["main"],
            "area": self.state.areas["A"],
            "session": self.state.tally_session_id,
        }
        if with_event:
            ids["event"] = self.state.event_id
        return ids

    def sign_transmission_package(self, token, p12):
        contents = (transmission.KIT / p12).read_bytes()
        upload = Hasura(token=token).query(
            """mutation ($size: Int!, $event: String!) {
              get_upload_url(name: "certificate.p12", media_type: "application/x-pkcs12",
                             size: $size, is_public: false, is_local: true,
                             election_event_id: $event) { url document_id }
            }""",
            {"size": len(contents), "event": self.state.event_id},
        )["get_upload_url"]
        response = Http().request(
            "PUT",
            upload["url"],
            data=contents,
            headers={"Content-Type": "application/x-pkcs12"},
        )
        self.assertEqual(response.status, 200)
        Hasura(token=token, role="miru-sign").query(
            """mutation ($election: uuid!, $area: uuid!, $session: uuid!, $document: uuid!, $password: String!) {
              upload_signature(election_id: $election, area_id: $area, tally_session_id: $session,
                               document_id: $document, password: $password) { __typename }
            }""",
            {
                **self.transmission_ids(with_event=False),
                "document": upload["document_id"],
                "password": transmission.P12_PASSWORD,
            },
        )

    def download_transmission_file(self, token, document_id):
        """Record the download as the page does, then fetch the file."""
        recorded = Hasura(token=token, role="miru-download").query(
            """mutation ($event: uuid!, $election: uuid!, $area: uuid!, $session: uuid!, $document: uuid!) {
              record_transmission_download(election_event_id: $event, election_id: $election, area_id: $area,
                                           tally_session_id: $session, document_id: $document) { file_name sha256 }
            }""",
            {**self.transmission_ids(), "document": document_id},
        )["record_transmission_download"]
        url = Hasura(token=token).query(
            """query ($event: String, $document: String!) {
              fetchDocument(election_event_id: $event, document_id: $document) { url }
            }""",
            {"event": self.state.event_id, "document": document_id},
        )["fetchDocument"]["url"]
        response = http_get(url)
        self.assertEqual(response.status, 200)
        contents = response.body
        self.assertEqual(
            hashlib.sha256(contents).hexdigest().upper(), recorded["sha256"], recorded
        )
        folder = OUTPUT / "transmission"
        folder.mkdir(parents=True, exist_ok=True)
        (folder / recorded["file_name"]).write_bytes(contents)
        return recorded, contents

    def verify_transmission(self, package_path, *extra, key=None):
        return self.cli.run(
            "step",
            "verify-transmission-package",
            str(package_path),
            "--key",
            str(key or transmission.DESTINATION_KEY),
            "--ovcs-key",
            str(self.cli.directory / "ovcs-public-key.pem"),
            "--ca",
            str(self.cli.directory / "event-ca.pem"),
            "--certificates",
            str(transmission.SBEI_CERTIFICATES),
            "--required-signatures",
            str(transmission.REQUIRED_SIGNATURES),
            *extra,
            check=False,
        )

    def test_d_er_transmission_manual_receipt(self):
        """T2-T7: the ER file is generated, signed by two SBEIs, downloaded with its log, and verified on receipt."""
        self.requires("journey 2c", "journey 7")
        self.grant_sbei_role(ENV["ADMIN_USERNAME"])
        admin_token = self.admin_token()
        sbei_name, sbei_token = self.sbei_account()
        transmission.loader.load(
            self.admin,
            transmission.CONFIG,
            self.state.event_id,
            self.state.elections["main"],
            self.state.areas["A"],
            [ENV["ADMIN_USERNAME"], sbei_name],
            scope=transmission.loader.SCOPE_PACKAGE,
        )

        # T2: generate. The destination has no address: manual receipt.
        created = Hasura(token=admin_token, role="miru-create").query(
            """mutation ($event: uuid!, $election: uuid!, $area: uuid!, $session: uuid!) {
              create_transmission_package(election_event_id: $event, election_id: $election, area_id: $area,
                                          tally_session_id: $session, force: false) {
                error_msg task_execution { id }
              }
            }""",
            self.transmission_ids(),
        )["create_transmission_package"]
        self.assertIsNone(created["error_msg"], created)
        task_id = created["task_execution"]["id"]

        def generated():
            (task,) = self.admin.query(
                "query ($id: uuid!) { sequent_backend_tasks_execution(where: {id: {_eq: $id}}) { execution_status logs } }",
                {"id": task_id},
            )["sequent_backend_tasks_execution"]
            if task["execution_status"] == "FAILED":
                raise AssertionError(f"Generating the package failed: {task['logs']}")
            return task["execution_status"] == "SUCCESS" and self.transmission_package()

        package = wait_until("the transmission package", generated, timeout=300, interval=3)
        (server,) = package["servers"]
        self.assertEqual((server["name"], server["address"]), ("CCS Manila (SBOC)", ""))
        (document,) = package["documents"]
        hashes = document["sha256"]
        self.assertRegex(hashes["eml"], r"^[0-9A-F]{64}$")
        self.assertTrue(document["document_ids"]["csv"])
        self.assertIn("BEGIN PUBLIC KEY", package["ovcs_public_key"])
        self.assertEqual(document["signatures"], [])
        sent = Hasura(token=admin_token, role="miru-send").execute(
            """mutation ($election: uuid!, $area: uuid!, $session: uuid!) {
              send_transmission_package(election_id: $election, area_id: $area, tally_session_id: $session) { __typename }
            }""",
            self.transmission_ids(with_event=False),
        )
        self.assertIn("receives it by hand", json.dumps(sent.get("errors")))

        # T3: two of the three SBEIs sign; each signature seals the package again.
        self.sign_transmission_package(admin_token, "sbei-madrid-1.p12")
        self.sign_transmission_package(sbei_token, "sbei-madrid-2.p12")
        package = self.transmission_package()
        self.assertEqual(len(package["documents"]), 3)
        latest = package["documents"][-1]
        self.assertEqual(
            sorted(s["sbei_miru_id"] for s in latest["signatures"]),
            ["SBEI-MADRID-01", "SBEI-MADRID-02"],
        )
        self.assertEqual(latest["sha256"]["eml"], hashes["eml"])
        self.assertNotEqual(latest["sha256"]["all_servers"], hashes["all_servers"])

        # T4: download the package, the EML and the results CSV; each is logged.
        ids = latest["document_ids"]
        downloads = {
            kind: self.download_transmission_file(sbei_token, ids[kind])
            for kind in ("all_servers", "eml", "csv")
        }
        self.assertEqual(downloads["eml"][0]["sha256"], hashes["eml"])
        self.assertEqual(downloads["all_servers"][0]["file_name"], "all_servers.zip")
        logs = [line["log_text"] for line in self.transmission_package()["logs"]]
        for recorded, _ in downloads.values():
            line = f"Downloaded {recorded['file_name']} (SHA-256 {recorded['sha256']}) by "
            self.assertTrue(any(log.startswith(line) for log in logs), (line, logs))
        self.wait_for_log(self.state.event_id, {"TransmissionFileDownloaded": 3})

        # T5: the XML is EML 510 and the CSV has the same votes as the tally.
        eml = downloads["eml"][1].decode()
        self.assertIn('<EML Id="510"', eml)
        self.assertIn(f"<TransactionId>{latest['transaction_id']}</TransactionId>", eml)
        rows = list(csv.DictReader(io.StringIO(downloads["csv"][1].decode())))
        votes = {
            row["candidate_id"]: int(row["votes"])
            for row in rows
            if row["row"] == "CANDIDATE"
        }
        ccs_ids = dict(
            zip(sorted(fixtures.AREA["A"].candidates), transmission.sample_candidates())
        )
        self.assertEqual(
            votes,
            {ccs_ids[name]: count for name, count in self.expected("A").items()},
        )
        for candidate_id, count in votes.items():
            self.assertRegex(
                eml,
                rf'IdNumber="{candidate_id}">[\s\S]*?<ValidVotes>{count}</ValidVotes>',
            )

        # T6: on the receiving computer, offline, with the destination's key.
        (self.cli.directory / "ovcs-public-key.pem").write_text(
            package["ovcs_public_key"]
        )
        (self.cli.directory / "event-ca.pem").write_text(transmission.ca_bundle())
        received = self.cli.directory / "all_servers.zip"
        received.write_bytes(downloads["all_servers"][1])
        code, output = self.verify_transmission(
            received, "--expect-sha256", transmission.grouped(hashes["eml"])
        )
        self.assertEqual(code, 0, output)
        self.assertIn(transmission.STATION_ID, output)
        self.assertIn(latest["transaction_id"], output)

        # T7: altered copies are refused.
        altered = {
            "without-a-signature": transmission.without_a_member_signature,
            "forged-hash": transmission.with_a_forged_hash,
            "changed-byte": transmission.with_a_changed_byte,
        }
        for name, alter in altered.items():
            path = self.cli.directory / f"{name}.zip"
            path.write_bytes(alter(downloads["all_servers"][1]))
            code, output = self.verify_transmission(path)
            self.assertNotEqual(code, 0, f"{name}: {output}")
        code, output = self.verify_transmission(
            received, key=transmission.OTHER_DESTINATION_KEY
        )
        self.assertNotEqual(code, 0, output)
        code, output = self.verify_transmission(received, "--expect-sha256", "0" * 64)
        self.assertNotEqual(code, 0, output)
        self.passed("ER transmission")

    def test_e_transmission_report(self):
        """The Transmission Report of the sample Post is generated as a PDF and downloaded; its fields match the sample configuration and the tally."""
        self.requires("ER transmission")
        token = self.admin_token()
        generated = Hasura(token=token, role="transmission-report-generate").query(
            """mutation ($tenant: String!, $event: uuid!, $election: uuid, $session: String) {
              generate_transmission_report(tenant_id: $tenant, election_event_id: $event,
                                           election_id: $election, tally_session_id: $session) {
                document_id task_execution { id }
              }
            }""",
            {
                "tenant": TENANT_ID,
                "event": self.state.event_id,
                "election": self.state.elections["main"],
                "session": self.state.tally_session_id,
            },
        )["generate_transmission_report"]
        task_id = generated["task_execution"]["id"]

        def finished():
            (task,) = self.admin.query(
                "query ($id: uuid!) { sequent_backend_tasks_execution(where: {id: {_eq: $id}}) { execution_status logs } }",
                {"id": task_id},
            )["sequent_backend_tasks_execution"]
            if task["execution_status"] == "FAILED":
                raise AssertionError(f"Generating the report failed: {task['logs']}")
            return task["execution_status"] == "SUCCESS"

        wait_until("the transmission report", finished, timeout=300, interval=3)
        url = Hasura(token=token).query(
            """query ($event: String, $document: String!) {
              fetchDocument(election_event_id: $event, document_id: $document) { url }
            }""",
            {"event": self.state.event_id, "document": generated["document_id"]},
        )["fetchDocument"]["url"]
        response = http_get(url)
        self.assertEqual(response.status, 200)
        self.assertTrue(response.body.startswith(b"%PDF-"), response.body[:16])
        folder = OUTPUT / "transmission"
        folder.mkdir(parents=True, exist_ok=True)
        pdf = folder / "transmission_report.pdf"
        pdf.write_bytes(response.body)
        layout = subprocess.run(
            ["pdftotext", "-layout", str(pdf), "-"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout
        (folder / "transmission_report.txt").write_text(layout)
        # The template prints titles and names in capitals.
        text = " ".join(layout.split()).upper()

        # The sample Post (one election) has one country (area A).
        post = transmission.CONFIG["post"]["annotations"]
        country = transmission.CONFIG["country"]["annotations"]
        registered = int(country["miru:registered-voters"])
        counted = len(
            {voter for voter, area, _, _ in self.state.accepted if area == self.state.areas["A"]}
        )
        self.assertTrue(counted)
        (destination,) = country["miru:area-ccs-servers"]
        expected = [
            "TRANSMISSION REPORT",
            f"Geographical Region: {post['miru:geographical-region']}",
            f"Post: {post['miru:voting-center']}",
            f"Country: {country['miru:area-country']}",
            f"Voting Center: {post['miru:voting-center']}",
            f"Polling Station ID: {country['miru:area-station-id']}",
            f"Polling Station: {country['miru:area-station-name']}",
            f"Number of Registered Voters: {registered:,}",
            f"Number of Ballots Counted: {counted:,}",
            f"Voters Turnout (%): {counted / registered * 100:.2f}%",
            f"Server name: {destination['name']} {destination['tag']}",
            # Received by hand: the package is never sent over the network.
            "Transmission status: Not Transmitted",
            "Received status: Not Received",
            "The Special Board of Election Inspectors",
            "Results hash:",
            "Report hash:",
            "End of Report",
        ]
        for sbei in transmission.CONFIG["election_event"]["annotations"]["miru:sbei-users"]:
            expected.append(f"{sbei['miru_name']} {sbei['miru_role']}")
        for line in expected:
            self.assertIn(line.upper(), text)
        self.passed("transmission report")

    def generate_voters_who_voted(self, token, event_id, election_id=None):
        """Generate the list as the Reports tab does; returns its downloaded bytes."""
        (report,) = self.admin.query(
            """mutation ($row: sequent_backend_report_insert_input!) {
              insert_sequent_backend_report(objects: [$row]) { returning { id } }
            }""",
            {
                "row": {
                    "tenant_id": TENANT_ID,
                    "election_event_id": event_id,
                    "election_id": election_id,
                    "report_type": "OV_WHO_VOTED",
                }
            },
        )["insert_sequent_backend_report"]["returning"]
        generated = Hasura(token=token, role="report-generate").query(
            """mutation ($report: String!, $tenant: String!, $event: String) {
              generate_report(report_id: $report, report_mode: "REAL",
                              tenant_id: $tenant, election_event_id: $event) {
                document_id task_execution { id }
              }
            }""",
            {"report": report["id"], "tenant": TENANT_ID, "event": event_id},
        )["generate_report"]
        task_id = generated["task_execution"]["id"]

        def finished():
            (task,) = self.admin.query(
                "query ($id: uuid!) { sequent_backend_tasks_execution(where: {id: {_eq: $id}}) { execution_status logs } }",
                {"id": task_id},
            )["sequent_backend_tasks_execution"]
            if task["execution_status"] == "FAILED":
                raise AssertionError(f"Generating the list failed: {task['logs']}")
            return task["execution_status"] == "SUCCESS"

        wait_until("the list of voters who voted", finished, timeout=300, interval=3)
        url = Hasura(token=token).query(
            """query ($event: String, $document: String!) {
              fetchDocument(election_event_id: $event, document_id: $document) { url }
            }""",
            {"event": event_id, "document": generated["document_id"]},
        )["fetchDocument"]["url"]
        response = http_get(url)
        self.assertEqual(response.status, 200)
        return response.body

    def unpack_voters_who_voted(self, body, folder):
        """The PDF's text and the CSV's rows of one generation (a ZIP of both)."""
        self.assertTrue(body.startswith(b"PK"), body[:16])
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "list.zip").write_bytes(body)
        with zipfile.ZipFile(io.BytesIO(body)) as archive:
            names = archive.namelist()
            (pdf_name,) = [name for name in names if name.endswith(".pdf")]
            (csv_name,) = [name for name in names if name.endswith(".csv")]
            pdf_bytes, csv_bytes = archive.read(pdf_name), archive.read(csv_name)
        self.assertTrue(pdf_bytes.startswith(b"%PDF-"))
        (folder / "list.pdf").write_bytes(pdf_bytes)
        (folder / "list.csv").write_bytes(csv_bytes)
        layout = subprocess.run(
            ["pdftotext", "-layout", str(folder / "list.pdf"), "-"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout
        (folder / "list.txt").write_text(layout)
        fonts = subprocess.run(
            ["pdffonts", str(folder / "list.pdf")],
            check=True,
            capture_output=True,
            text=True,
        ).stdout
        (folder / "fonts.txt").write_text(fonts)
        # Subset fonts are named ABCDEF+Family.
        families = {
            line.split()[0].split("+", 1)[-1] for line in fonts.splitlines()[2:] if line.strip()
        }
        self.assertTrue(families)
        self.assertFalse(
            [f for f in families if any(m in f for m in voters_who_voted.CJK_FONT_MARKERS)],
            f"a CJK font is embedded: update the documented PDF limitation\n{fonts}",
        )
        return " ".join(layout.split()), voters_who_voted.read_csv(csv_bytes)

    def test_f_voters_who_voted(self):
        """The list of voters who actually voted, for all four Posts of a synthetic
        event and for one Post, as a PDF and a CSV of the same voters: a revoter
        once, a voter disabled after voting, never a voter who did not vote."""
        tag = self.tag + "-voted"
        document = voters_who_voted.election_event(ENV["VOTING_PORTAL_URL"], tag)
        event_id = self.import_event(document, "voters-who-voted")
        path = self.cli.directory / "voters-who-voted.csv"
        voters_who_voted.write_census(path, tag, document)
        self.step(
            "import-voters",
            "--election-event-id",
            event_id,
            "--file-path",
            str(path),
            "--is-local",
        )
        ceremony = StepCli.last_id(
            self.step(
                "start-key-ceremony",
                "--election-event-id",
                event_id,
                "--threshold",
                "2",
                "--automatic",
            )
        )

        def keys_ready():
            (row,) = self.admin.query(
                "query ($id: uuid!) { sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) { execution_status } }",
                {"id": ceremony},
            )["sequent_backend_keys_ceremony"]
            self.assertNotIn(row["execution_status"], ("FAILED", "CANCELLED"))
            return row["execution_status"] == "SUCCESS"

        wait_until("the four Posts' keys", keys_ready, timeout=600)
        self.step("publish", "--election-event-id", event_id)
        self.step(
            "update-event-voting-status",
            "--election-event-id",
            event_id,
            "--voting-status",
            "OPEN",
            "--voting-channel",
            "ONLINE",
        )
        portal = Portal(event_id, self.cli)
        realm = event_realm(event_id)
        for person in voters_who_voted.PEOPLE:
            name = voters_who_voted.username(tag, person)
            for vote in range(person.votes):
                token = portal.login(name)
                (file,) = portal.status(token)["get_ballot_files_urls"]["files"]
                style, _ = portal.ballot_style(file)
                option = ("Option One", "Option Two")[vote % 2]
                receipt, errors = portal.cast(token, portal.encrypt(style, option))
                self.assertIsNone(errors, f"{person.key} vote {vote + 1}")
                self.assertIsNotNone(receipt)
            if person.disabled_after_voting:
                user = self.keycloak.user(realm, name)
                user["enabled"] = False
                self.keycloak.admin(
                    "PUT", f"{realm}/users/{user['id']}", user, expect=(204,)
                )
        self.step(
            "update-event-voting-status",
            "--election-event-id",
            event_id,
            "--voting-status",
            "CLOSED",
            "--voting-channel",
            "ONLINE",
        )
        token = self.admin_token()
        # The import gives the elections new IDs: read them by external ID.
        posts = {
            election["external_id"]: election["id"]
            for election in self.admin.query(
                """query ($event: uuid!) {
                  sequent_backend_election(where: {election_event_id: {_eq: $event}}) { id external_id }
                }""",
                {"event": event_id},
            )["sequent_backend_election"]
        }
        post_ids = [posts[election["external_id"]] for election in document["elections"]]
        folder = OUTPUT / "voters_who_voted"
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "event.json").write_text(
            json.dumps(
                {
                    "event_id": event_id,
                    "event_name": fixtures.display_name(document["election_event"]),
                    "tag": tag,
                    "posts": post_ids,
                }
            )
        )

        # All Posts.
        text, rows = self.unpack_voters_who_voted(
            self.generate_voters_who_voted(token, event_id), folder / "all_posts"
        )
        expected = voters_who_voted.expected_rows(tag)
        self.assertEqual(len(rows), 6, rows)
        self.assertEqual(
            sorted(
                (row["election"], row["area"], row["last_name"], row["first_name"], row["username"])
                for row in rows
            ),
            sorted(
                (
                    row["election"],
                    row["area"],
                    voters_who_voted.defused(row["last_name"]),
                    row["first_name"],
                    row["username"],
                )
                for row in expected
            ),
        )
        self.assertEqual({row["record"] for row in rows}, {"found"})
        # Posts without a `post` annotation are named after their title.
        self.assertEqual(
            {row["post"] for row in rows}, {row["election"] for row in rows}
        )
        # The PDF lists the voters in the CSV's order.
        positions = [text.index(row["username"]) for row in rows]
        self.assertEqual(positions, sorted(positions))
        # Headings are drawn in capitals: compare them case-blind.
        self.assertNotIn("CONTINUED", text.upper())
        self.assertEqual(
            list(rows[0].keys()),
            [
                "election_id", "election_external_id", "election", "post", "area_id",
                "area", "number", "last_name", "first_name", "middle_name", "suffix",
                "username", "record", "date_voted",
            ],
        )
        # This synthetic event uses identified ballots; the CSV carries a
        # timezone-aware vote timestamp, never a ballot ID or choice.
        for row in rows:
            date_voted = datetime.fromisoformat(row["date_voted"].replace("Z", "+00:00"))
            self.assertIsNotNone(date_voted.utcoffset(), row["username"])
        # The PDF names the same voters, and nobody who did not vote.
        for row in expected:
            self.assertIn(row["username"], text)
        for person in voters_who_voted.PEOPLE:
            if person.votes == 0:
                self.assertNotIn(voters_who_voted.username(tag, person), text)
        for title in (post.title for post in voters_who_voted.POSTS):
            self.assertIn(title, text)
        self.assertIn("LIST OF VOTERS WHO ACTUALLY VOTED", text)
        self.assertIn("ALL POSTS · VOTERS WHO VOTED: 6", text.upper())
        # Names the renderer's fonts cover print exactly ("last, first").
        for person in voters_who_voted.PEOPLE:
            if person.key in voters_who_voted.PDF_PRINTED_KEYS:
                self.assertIn(f"{person.last_name}, {person.first_name}", text)
        # The CSV keeps the Chinese name and area exactly; the PDF cannot draw
        # them (see CJK_FONT_MARKERS), but still lists the voter's username.
        (cjk,) = [row for row in rows if row["username"].endswith("-cjk")]
        self.assertEqual((cjk["last_name"], cjk["first_name"]), ("李", "小龍"))
        self.assertEqual(cjk["area"], "Área Este 東")
        self.assertNotIn("ONE POST", text.upper())
        self.assertIn("No voter of this area has voted.", text)
        # The final template: the generating user printed as text, no QR code
        # (the list renders with scripts disabled).
        self.assertIn("Generated by:", text)
        self.assertIn("DATE VOTED", text.upper())
        self.assertIn("NO. OF EBS WITH VOTING PRIVILEGE WHO VOTED:", text.upper())
        # Area Norte Uno: the revoter and the disabled voter voted; the
        # non-voter is its one registered voter who did not.
        self.assertIn("No. of voters who voted: 2 No. of EBs with Voting Privilege who voted: 0 No. of voters who did not vote: 1 Total No. of voters: 3", text)

        # One Post.
        post3 = post_ids[2]
        text, rows = self.unpack_voters_who_voted(
            self.generate_voters_who_voted(token, event_id, post3), folder / "post_3"
        )
        self.assertEqual(
            sorted(row["username"] for row in rows),
            sorted(
                voters_who_voted.username(tag, person)
                for person in voters_who_voted.PEOPLE
                if person.area == "e1"
            ),
        )
        self.assertIn("'=Cruz", [row["last_name"] for row in rows])
        self.assertIn("ONE POST · VOTERS WHO VOTED: 2", text.upper())
        self.assertNotIn(voters_who_voted.POSTS[0].title.upper(), text.upper())
        self.passed("voters who voted")

    # Run by `python3 -m scripts.e2e.journeys sealed`, on a stack with the
    # sealed overlay (.devcontainer/docker-compose-ci-sealed.yml).

    def journey_sealed_trustee_keys(self):
        """Runners keep no keys file: they seal each keys ceremony's keys
        through the hsm-service, and each member restores the sealed file
        with a fresh step-up for the custody check and again for a tally."""
        self.assertEqual(ENV.get("STEP_E2E_TRUSTEE_KEYS_CUSTODY"), "HSM_SEALED")
        self.requires("journey 1")
        names = list(bootstrap.TRUSTEES)

        def sealed_trustees():
            rows = self.admin.query(
                """query ($tenant: uuid!, $names: [String!]!) {
                  sequent_backend_trustee(where: {tenant_id: {_eq: $tenant}, name: {_in: $names}}) {
                    id name annotations
                  }
                }""",
                {"tenant": TENANT_ID, "names": names},
            )["sequent_backend_trustee"]
            sealed = {
                row["name"]: row["id"]
                for row in rows
                if (row.get("annotations") or {}).get("keys_custody") == "HSM_SEALED"
            }
            return sealed if len(sealed) == len(names) else None

        trustee_ids = wait_until(
            "the runners' registrations of sealed keys", sealed_trustees, timeout=180
        )

        document = fixtures.election_event(
            ENV["VOTING_PORTAL_URL"], self.tag + "-sealed"
        )
        document["election_event"]["presentation"].update(
            ceremonies_policy="manual-ceremonies", batch_anonymity_policy="warn"
        )
        event_id = self.import_event(document, "sealed-custody")
        ceremony_id = StepCli.last_id(
            self.step(
                "start-key-ceremony",
                "--election-event-id",
                event_id,
                "--threshold",
                "2",
            )
        )

        def ceremony():
            (row,) = self.admin.query(
                "query ($id: uuid!) { sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) { execution_status status annotations } }",
                {"id": ceremony_id},
            )["sequent_backend_keys_ceremony"]
            self.assertNotIn(row["execution_status"], ("FAILED", "CANCELLED"), row)
            return row

        def sealed():
            row = ceremony()
            annotations = row.get("annotations") or {}
            markers = [
                annotations.get(f"trustee:sealed-keys:{trustee_ids[name]}")
                for name in names
            ]
            return row if row["status"].get("public_key_hash") and all(markers) else None

        ready = wait_until("the keys sealed by both runners", sealed, timeout=600)
        self.assertEqual(
            {t["name"]: t["keys_custody"] for t in ready["status"]["trustees"]},
            {name: "HSM_SEALED" for name in names},
        )

        apis = {}
        files = {}
        for name in names:
            token = self.keycloak.password_grant(
                TENANT_REALM,
                "api-key-client",
                name,
                ENV[f"{name.upper()}_PASSWORD"],
                ENV["API_KEY_CLIENT_SECRET"],
            )["access_token"]
            apis[name] = Hasura(token=token, role="trustee-ceremony")
            downloaded = apis[name].query(
                """mutation ($event: String!, $ceremony: String!) {
                  get_custody_request(object: {election_event_id: $event, keys_ceremony_id: $ceremony}) { custody_request_json }
                }""",
                {"event": event_id, "ceremony": ceremony_id},
            )["get_custody_request"]["custody_request_json"]
            file = json.loads(downloaded)
            self.assertEqual(
                {key: value for key, value in file.items() if key not in ("sealed", "sealed_at", "key_version", "key_id")},
                {
                    "format": "sequent-trustee-keys-v1",
                    "tenant_id": TENANT_ID,
                    "election_event_id": event_id,
                    "trustee": name,
                    "keys_ceremony_id": ceremony_id,
                },
            )
            self.assertEqual(file["key_id"], f"trustee-keys/{TENANT_ID}/{name}")
            # The file holds the keys only sealed: no private key in the clear.
            self.assertNotIn("private", downloaded.lower())
            files[name] = downloaded

        # A member's ordinary sign-in can't open the keys: the upload needs a
        # fresh step-up in the Admin Portal.
        with self.assertRaisesRegex(GraphQLError, "sign in again"):
            apis["trustee1"].query(
                """mutation ($input: jsonb!) { request_server_custody(object: $input) }""",
                {
                    "input": {
                        "election_event_id": event_id,
                        "keys_ceremony_id": ceremony_id,
                        "sealed_trustee_keys_json": files["trustee1"],
                    }
                },
            )
        (OUTPUT / "sealed-keys-files.json").write_text(json.dumps(files, indent=2))
        self.passed("sealed keys sealed")

        browser_url = ENV.get("STEP_E2E_SERVER_CUSTODY_BROWSER_URL")
        if not browser_url:
            return
        self.allow_custody_browser(browser_url)
        # STEP_E2E_SERVER_CUSTODY_VIDEO names the member whose browser is recorded.
        filmed = ENV.get("STEP_E2E_SERVER_CUSTODY_VIDEO")
        keys = {name: self.enroll_authenticator(name) for name in names}
        for name in names:
            result = self.custody_browser_call(
                browser_url,
                "/sealed-key-custody",
                name,
                event_id,
                ceremony_id,
                extra={"record": name == filmed, "totpKey": keys[name]},
            )
            self.assertEqual(json.loads(result["file"]), json.loads(files[name]))
            if name == filmed:
                video = {"video": result["video"], "marks": result["marks"]}
                (OUTPUT / "sealed-custody-video.json").write_text(json.dumps(video, indent=2))

        def checked():
            row = ceremony()
            statuses = {t["name"]: t["status"] for t in row["status"]["trustees"]}
            return row if set(statuses.values()) == {"CUSTODY_CONFIRMED"} else None

        done = wait_until("both custody checks", checked, timeout=120)
        self.assertEqual(done["execution_status"], "SUCCESS")
        self.passed("sealed keys checked")

        voters = fixtures.census(self.tag + "-sealed", {"A": 1})
        path = self.cli.directory / "sealed-voters.csv"
        fixtures.write_census(path, voters, {"A": f"e2e-main-{self.tag}-sealed"})
        self.step(
            "import-voters",
            "--election-event-id",
            event_id,
            "--file-path",
            str(path),
            "--is-local",
        )
        self.step("publish", "--election-event-id", event_id)
        self.step(
            "update-event-voting-status",
            "--election-event-id",
            event_id,
            "--voting-status",
            "OPEN",
            "--voting-channel",
            "ONLINE",
        )
        portal = Portal(event_id, self.cli)
        token = portal.login(voters[0].username)
        (ballot_file,) = portal.status(token)["get_ballot_files_urls"]["files"]
        style, _ = portal.ballot_style(ballot_file)
        self.assertEqual(style["public_key"]["public_key"], ready["status"]["public_key"])
        _, errors = portal.cast(token, portal.encrypt(style, "Alice"))
        self.assertIsNone(errors)
        self.step(
            "update-event-voting-status",
            "--election-event-id",
            event_id,
            "--voting-status",
            "CLOSED",
            "--voting-channel",
            "ONLINE",
        )
        tally_id = StepCli.last_id(
            self.step(
                "start-tally",
                "--election-event-id",
                event_id,
                "--tally-type",
                "ELECTORAL_RESULTS",
            )
        )
        # The same sealed file opens the keys again for the tally, after
        # another step-up.
        for name in names:
            result = self.custody_browser_call(
                browser_url,
                "/sealed-tally-custody",
                name,
                event_id,
                ceremony_id,
                tally_id,
                extra={"totpKey": keys[name]},
            )
            self.assertEqual(json.loads(result["file"]), json.loads(files[name]))
        self.step(
            "update-tally",
            "--election-event-id",
            event_id,
            "--tally-id",
            tally_id,
            "--status",
            "IN_PROGRESS",
        )

        def tallied():
            (row,) = self.admin.query(
                "query ($id: uuid!) { sequent_backend_tally_session(where: {id: {_eq: $id}}) { execution_status } }",
                {"id": tally_id},
            )["sequent_backend_tally_session"]
            if row["execution_status"] in ("FAILED", "CANCELLED"):
                row["executions"] = self.admin.query(
                    "query($tally: uuid!) { sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $tally}}, order_by: {created_at: desc}, limit: 1) { status } }",
                    {"tally": tally_id},
                )["sequent_backend_tally_session_execution"]
            self.assertNotIn(row["execution_status"], ("FAILED", "CANCELLED"), row)
            return row["execution_status"] == "SUCCESS"

        wait_until("the tally with the sealed keys", tallied, timeout=900)
        contest = style["contests"][0]
        counted = self.admin.query(
            """query ($event: uuid!, $contest: uuid!) {
              sequent_backend_results_contest(where: {election_event_id: {_eq: $event}, contest_id: {_eq: $contest}}) { total_votes total_valid_votes }
              sequent_backend_results_contest_candidate(where: {election_event_id: {_eq: $event}, contest_id: {_eq: $contest}}) { candidate_id cast_votes }
            }""",
            {"event": event_id, "contest": contest["id"]},
        )
        self.assertEqual(
            counted["sequent_backend_results_contest"],
            [{"total_votes": 1, "total_valid_votes": 1}],
        )
        alice = next(
            c["id"] for c in contest["candidates"] if candidate_name(c) == "Alice"
        )
        self.assertEqual(
            [
                r["cast_votes"]
                for r in counted["sequent_backend_results_contest_candidate"]
                if r["candidate_id"] == alice
            ],
            [1],
        )
        self.assertEqual(Http().get(browser_url + "/health").json()["failures"], [])
        self.passed("sealed keys tallied")

    def test_g_voter_edit_keeps_identity_document(self):
        """Saving a voter edit of another field keeps its passport ID, type and verification.

        Drives the admin portal's request through real Hasura `edit_user`,
        Harvest /edit-user and Keycloak (meta#15509). Runs last: the extra
        voter would change the voter counts earlier journeys check.
        """
        self.requires("journey 2")
        realm = event_realm(self.state.event_id)

        # The fixture realm does not declare the identity attributes and has
        # no unmanaged-attribute policy, so Keycloak would drop them. Declare
        # them admin-only, as the biometric preset does, without the
        # `sequent.secret` annotation, and restore the profile afterwards.
        original_profile = self.keycloak.admin("GET", f"{realm}/users/profile")
        profile = copy.deepcopy(original_profile)
        declared = {attribute["name"] for attribute in profile["attributes"]}
        for name in IDENTITY_DOCUMENT:
            if name not in declared:
                profile["attributes"].append(
                    {
                        "name": name,
                        "displayName": name,
                        "permissions": {"view": ["admin"], "edit": ["admin"]},
                        "multivalued": False,
                    }
                )
        self.keycloak.admin("PUT", f"{realm}/users/profile", profile)

        # A synthetic voter with a stored, verified passport (no real data).
        username = f"e2e-idkeep-{self.tag}"
        email = f"{username}@example.invalid"
        stored = {
            ID_CARD_TYPE: ["Passport"],
            ID_CARD_NUMBER: [f"TEST-ONLY-{self.tag}"],
            ID_CARD_VERIFIED: ["VERIFIED"],
            "area-id": [self.state.areas["A"]],
            "authorized-election-ids": [f"e2e-main-{self.tag}"],
        }
        user_id = None
        try:
            self.keycloak.admin(
                "POST",
                f"{realm}/users",
                {
                    "username": username,
                    "enabled": True,
                    "email": email,
                    "firstName": "Before",
                    "lastName": "Synthetic",
                    "attributes": stored,
                },
                expect=(201,),
            )
            user = self.keycloak.user(realm, username)
            user_id = user["id"]
            # Precondition: Keycloak stored the declared identity attributes.
            for name in IDENTITY_DOCUMENT:
                self.assertEqual(user["attributes"].get(name), stored[name], name)

            api = Hasura(token=self.admin_token(), role="voter-write")

            def edit(**body):
                result = api.query(
                    EDIT_USER,
                    {
                        "body": {
                            "tenant_id": TENANT_ID,
                            "election_event_id": self.state.event_id,
                            "user_id": user_id,
                            "enabled": True,
                            **body,
                        }
                    },
                )["edit_user"]
                # The fixture event is not a Datafix event: the save is synchronous.
                self.assertIsNone(result["task_execution"])
                self.assertEqual(result["user"]["id"], user_id)
                return self.keycloak.user(realm, username)

            # The form's request for a secret ID: the ID is left out of
            # `attributes` and nothing is in `secret_attributes`.
            saved = edit(
                first_name="After",
                last_name="Synthetic",
                email=email,
                attributes={
                    "area-id": stored["area-id"],
                    "authorized-election-ids": stored["authorized-election-ids"],
                    ID_CARD_VERIFIED: stored[ID_CARD_VERIFIED],
                },
                secret_attributes={},
            )
            self.assertEqual(saved["firstName"], "After")
            for name in IDENTITY_DOCUMENT:
                self.assertEqual(saved["attributes"].get(name), stored[name], name)

            # The form's request for a plaintext ID: every stored attribute is
            # sent back as saved (Harvest refuses any tenant-id in the body).
            echoed = {
                name: values
                for name, values in saved["attributes"].items()
                if name != "tenant-id"
            }
            saved = edit(first_name="Again", attributes=echoed, secret_attributes={})
            self.assertEqual(saved["firstName"], "Again")
            for name in IDENTITY_DOCUMENT:
                self.assertEqual(saved["attributes"].get(name), stored[name], name)

            # An explicit ID change stores the new number. The type is not sent
            # and must be kept. Whether a change should also reset the
            # verification is an open product question (meta#15509), so the
            # flag is neither sent nor asserted here.
            changed = [f"TEST-ONLY-NEW-{self.tag}"]
            saved = edit(attributes={ID_CARD_NUMBER: changed}, secret_attributes={})
            self.assertEqual(saved["attributes"].get(ID_CARD_NUMBER), changed)
            self.assertEqual(
                saved["attributes"].get(ID_CARD_TYPE), stored[ID_CARD_TYPE]
            )
            self.assertEqual(saved["firstName"], "Again")
        finally:
            # Restore the profile even if the voter cleanup fails.
            try:
                if user_id is None:
                    found = self.keycloak.admin(
                        "GET", f"{realm}/users?username={username}&exact=true"
                    )
                    user_id = found[0]["id"] if found else None
                if user_id is not None:
                    self.keycloak.admin(
                        "DELETE", f"{realm}/users/{user_id}", expect=(204,)
                    )
            finally:
                self.keycloak.admin("PUT", f"{realm}/users/profile", original_profile)
        self.passed("voter edit keeps identity document")
