# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
import base64
import contextlib
import hashlib
import io
import json
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent)]
import fake_stack  # noqa: E402
import loadtest  # noqa: E402
import report  # noqa: E402

STEP_CLI = """#!/usr/bin/env python3
import json, sys, uuid
if sys.argv[1:3] == ["load", "encrypt"]:
    style = json.load(open(sys.argv[3]))
    for _ in range(int(sys.argv[5])):
        print(json.dumps({"electionId": "e", "ballotId": uuid.uuid4().hex, "content": json.dumps({"area": style["area"]})}))
"""


class Journey(unittest.TestCase):
    """The client against a fake stack: every command of the standard run."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.data = Path(folder.name)
        step_cli = self.data / "step-cli"
        step_cli.write_text(STEP_CLI)
        step_cli.chmod(0o755)
        for name, value in (("EVENTS", self.data), ("STEP_CLI", step_cli)):
            patch = mock.patch.object(loadtest, name, value)
            patch.start()
            self.addCleanup(patch.stop)
        areas = {f"area-{n}": f"r{n}:p{n}" for n in range(6)}
        self.stack = fake_stack.FakeStack(loadtest.pem_body(loadtest.IDP_CERT), areas)
        self.addCleanup(self.stack.close)

    def command(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = loadtest.main([str(a) for a in args])
        return code, out.getvalue() + err.getvalue()

    def prepare(self, name, *options, batches=2):
        return self.command(
            "prepare-ballots", "--saml", "--event", "event", "--name", name, "--namespace", name, "--event-id",
            fake_stack.EVENT, "--tenant-id", fake_stack.TENANT, "--keycloak-url", self.stack.url, "--graphql-url",
            self.stack.url + "/v1/graphql", "--portal-url", self.stack.portal, "--admin-password", "secret",
            "--route", "off", "--batches", batches, "--batch-size", 12, *options)

    def load(self, command, name, *options):
        return self.command(command, "saml", "--ballots", f"event/ballots/{name}", "--route", "off", "--containers",
                            "off", "--sample-every", 0.2, *options)

    def ledger(self, name):
        return loadtest.ledger_entries(self.data / "event/ballots" / name)

    def test_seed_warm_vote_and_report(self):
        self.assertEqual(self.prepare("one")[0], 0)
        self.assertEqual(self.stack.logins, 6)
        code, text = self.load("run-login", "one", "--batches", "all", "--fraction", 0.5, "-c", 4)
        self.assertEqual((code, self.stack.votes), (0, {}), text)
        code, text = self.load("warm", "one", "--batches", 0, "-c", 2, "--seconds", 0.5, "--threads", 2)
        self.assertEqual((code, self.stack.votes), (0, {}), text)
        self.assertGreater(self.stack.status_calls, 10)
        code, text = self.load("run", "one", "--batches", "0", "-c", 3)
        self.assertEqual((code, len(self.stack.votes)), (0, 12), text)
        for voted_in, encrypted_for in self.stack.votes.values():
            self.assertEqual(voted_in, encrypted_for)
        modes = [(e["mode"], e["cast"], e["new_users"], e["existing_users"]) for e in self.ledger("one")]
        self.assertEqual(modes[:2], [("run-login-saml", 0, 6, 0)] * 2)
        self.assertEqual(modes[2][:2], ("warm-saml", 0))
        self.assertEqual((modes[3][0], modes[3][1], modes[3][2] + modes[3][3]), ("run-saml", 12, 12))
        self.assertGreaterEqual(modes[3][3], 6)

        summary, measured = report.summarize("event/ballots/one")
        self.assertEqual([s["mode"] for s in summary["steps"]], [m[0] for m in modes])
        self.assertIn("| 3 | 12 | 0 |", "\n".join(report.show_lines(summary)))
        self.assertIn("run-saml, batch 0", "\n".join(report.timeline_lines(measured)))

    def test_a_batch_is_not_voted_twice_by_accident(self):
        self.prepare("one")
        self.assertEqual(self.load("run", "one", "--batches", 0, "-c", 2)[0], 0)
        code, text = self.load("run", "one", "--batches", 0, "-c", 2)
        self.assertEqual(code, 2)
        self.assertIn("already has votes", text)
        self.assertEqual(self.load("run", "one", "--batches", 0, "-c", 2, "--allow-used")[0], 0)
        self.assertEqual(self.ledger("one")[-1]["already_voted"], 12)

    def test_exit_code_follows_max_failed(self):
        self.prepare("one")
        self.stack.fail_casts = 2
        self.assertEqual(self.load("run", "one", "--batches", 0, "-c", 2, "--max-failed", 2)[0], 0)
        self.stack.fail_casts = 2
        code, text = self.load("run", "one", "--batches", 1, "-c", 2, "--max-failed", 1)
        self.assertEqual(code, 1)
        self.assertIn("internal unavailable", text)

    def test_from_set_logs_in_once_per_election(self):
        self.prepare("one")
        before = self.stack.logins
        code, text = self.prepare("two", "--from-set", "event/ballots/one")
        self.assertEqual((code, self.stack.logins - before), (0, len(fake_stack.ELECTIONS)), text)
        self.assertEqual(self.load("run", "one", "--batches", 0, "-c", 2)[0], 0)
        self.assertEqual(self.load("run", "two", "--batches", 0, "-c", 2)[0], 0)
        self.assertEqual(len(self.stack.votes), 24)

    def test_from_set_refuses_an_outdated_publication(self):
        self.prepare("one")
        self.stack.version = "v2"
        code, text = self.prepare("two", "--from-set", "event/ballots/one")
        self.assertEqual(code, 2)
        self.assertIn("published again", text)
        self.assertFalse((self.data / "event/ballots/two").exists())

    def test_from_set_refuses_the_same_voters_and_changed_areas(self):
        self.prepare("one")
        code, text = self.prepare("two", "--from-set", "event/ballots/one", "--namespace", "one")
        self.assertEqual(code, 2)
        self.assertIn("same --namespace", text)
        self.stack.areas["area-9"] = "r9:p9"
        self.stack.by_key["r9:p9"] = "area-9"
        code, text = self.prepare("three", "--from-set", "event/ballots/one")
        self.assertEqual(code, 2)
        self.assertIn("1 areas are new", text)

    def test_votes_stop_when_the_event_was_published_again(self):
        self.prepare("one")
        self.stack.version = "v2"
        code, text = self.load("run", "one", "--batches", 0, "-c", 2)
        self.assertEqual((code, self.stack.votes), (1, {}))
        self.assertIn("publication changed", text)

    def test_batch_smaller_than_the_area_count_is_reported(self):
        self.assertIn("only the first 4 get votes", self.prepare("one", "--batch-size", 4)[1])


class Target(unittest.TestCase):
    def check(self, keycloak, **options):
        cfg = mock.Mock(keycloak_url=keycloak, graphql_url="http://localhost/v1/graphql", event_id="e",
                        **{"allow_http": False, "confirm_host": None, **options})
        with contextlib.redirect_stdout(io.StringIO()), mock.patch("sys.stdin.isatty", return_value=False):
            loadtest.check_target(cfg, "test")

    def test_remote_host_must_be_confirmed(self):
        self.check("http://localhost:8090")
        self.check("https://login.example.org/auth", confirm_host="login.example.org")
        for host in (None, "", "other.example.org"):
            with self.subTest(host=host), self.assertRaises(loadtest.Fatal):
                self.check("https://login.example.org/auth", confirm_host=host)

    def test_no_credentials_over_plain_http(self):
        with self.assertRaisesRegex(loadtest.Fatal, "not HTTPS"):
            self.check("http://login.example.org/auth", confirm_host="login.example.org")
        self.check("http://keycloak:8090", confirm_host="keycloak", allow_http=True)


class Pieces(unittest.TestCase):
    def test_full_load_leaves_out_the_ramp_and_the_tail(self):
        def sample(elapsed, in_flight, cast):
            return {"elapsed_s": elapsed, "interval_s": 5, "in_flight": in_flight, "outcomes": {"cast": cast}}

        samples = [sample(5, 40, 10), sample(35, 100, 500), sample(40, 98, 520), sample(45, 60, 200)]
        self.assertEqual(loadtest.full_load(samples, 100, 30, "cast"), (102.0, 10))
        self.assertEqual(loadtest.full_load(samples[:1], 100, 30, "cast"), (None, 0))

    def test_saml_signature_verifies(self):
        key = loadtest.rsa_numbers(base64.b64decode(loadtest.pem_body(loadtest.IDP_KEY)))
        signer = loadtest.RsaSigner(key)
        signer.native = None
        idp = {"idp_entity_id": "idp", "sp_entity_id": "sp", "acs_url": "https://example.org/acs?a=1&b=2"}
        xml = base64.b64decode(loadtest.saml_response(idp, signer, "CERT", "u@example.org", [("a", "x<y")], 60)).decode()
        info = re.search(r"<ds:SignedInfo>.*?</ds:SignedInfo>", xml).group(0)
        info = info.replace("<ds:SignedInfo>", f'<ds:SignedInfo xmlns:ds="{loadtest.DS_NS}">')
        value = int.from_bytes(base64.b64decode(re.search(r"<ds:SignatureValue>(.*?)<", xml).group(1)), "big")
        self.assertTrue(pow(value, key["e"], key["n"]).to_bytes(256, "big")
                        .endswith(hashlib.sha256(info.encode()).digest()))
        assertion = re.search(r"<saml:Assertion .*</saml:Assertion>", xml).group(0)
        assertion = re.sub(r"<ds:Signature .*</ds:Signature>", "", assertion)
        digest = base64.b64encode(hashlib.sha256(assertion.encode()).digest()).decode()
        self.assertIn(f"<ds:DigestValue>{digest}<", xml)

    def test_parse_batches(self):
        self.assertEqual(loadtest.parse_batches("0,2-3", 5), [0, 2, 3])
        self.assertEqual(loadtest.parse_batches("unused:2", 5, {0, 2}), [1, 3])
        for spec in ("5", "x", "unused"):
            with self.subTest(spec=spec), self.assertRaises(loadtest.Fatal):
                loadtest.parse_batches(spec, 5, set(range(5)))

    def test_lookup_table_formats(self):
        self.assertEqual(loadtest.parse_lookup_table("# note\nr1:p1,A\nB=r1:08..r1:10,r2:1\n"),
                         {"A": ["r1:p1"], "B": ["r1:08", "r1:09", "r1:10", "r2:1"]})
        with self.assertRaises(loadtest.Fatal):
            loadtest.parse_lookup_table("A=x..y")


if __name__ == "__main__":
    unittest.main()
