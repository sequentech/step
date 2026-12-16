# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline tests of the Explorer evidence capture (common/evidence.py) against a fake stack.

python3 -m unittest scripts.e2e.robot.battery.common.test_evidence
"""

import io
import json
import os
import re
import tempfile
import unittest
import zipfile
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

from scripts.e2e.robot.battery.common import evidence

EVENT = "11111111-1111-4111-8111-111111111111"
TENANT = "22222222-2222-4222-8222-222222222222"
ELECTION = "33333333-3333-4333-8333-333333333333"
AREA_A, AREA_B = "44444444-4444-4444-8444-44444444444a", "44444444-4444-4444-8444-44444444444b"
SESSION, RESULTS = "55555555-5555-4555-8555-555555555555", "66666666-6666-4666-8666-666666666666"
JWT = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJhZG1pbiJ9.c2lnbmF0dXJl"
COLUMNS = {
    "sequent_backend_election_event": ["id", "tenant_id", "presentation", "annotations", "status"],
    "sequent_backend_election": ["id", "election_event_id", "status", "presentation"],
    "sequent_backend_contest": ["id", "election_event_id", "election_id"],
    "sequent_backend_candidate": ["id", "election_event_id", "contest_id"],
    "sequent_backend_area": ["id", "election_event_id", "name"],
    "sequent_backend_area_contest": ["id", "election_event_id", "area_id", "contest_id"],
    "sequent_backend_tally_session": ["id", "tenant_id", "election_event_id", "execution_status"],
    "sequent_backend_tally_session_execution": [
        "id", "tally_session_id", "results_event_id", "current_message_id", "documents",
    ],
    "sequent_backend_results_election": ["id", "results_event_id", "total_voters"],
    "sequent_backend_results_contest": ["id", "results_event_id", "total_votes"],
    "sequent_backend_results_contest_candidate": ["id", "results_event_id", "cast_votes"],
    "sequent_backend_results_election_area": ["id", "results_event_id", "area_id"],
    "sequent_backend_results_area_contest": ["id", "results_event_id", "area_id"],
    "sequent_backend_results_area_contest_candidate": ["id", "results_event_id", "cast_votes"],
    "sequent_backend_tasks_execution": ["id", "election_event_id", "name", "execution_status", "logs"],
    "ElectoralLogRow": ["id", "statement_kind", "message", "user_id"],
}  # fmt: skip


SIGNING_KEY = 'signing_key = "c3ludGhldGljIHNpZ25pbmcga2V5"'


def zipped(padding=0):
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        if padding:
            archive.writestr("padding.bin", b"\0" * padding)
        archive.writestr("export.json", json.dumps({"election_event": {"id": EVENT}}))
        archive.writestr(f"export_protocol_manager_keys-{EVENT}.csv", f'election_id,key\n,"{SIGNING_KEY}"\n')
        archive.writestr("publication_files/p/event.json", "{}", zipfile.ZIP_DEFLATED)
    return buffer.getvalue()


class FakeStack:
    """Hasura, the actions and the document store of one tallied event, answering by query text."""

    def __init__(self, **overrides):
        self.time = 0.0
        self.calls = []
        self.tallied = True
        self.published = True
        self.export_status = ["RUNNING", "SUCCESS"]
        self.log_entries = [
            {"id": index, "statement_kind": "KeyInsertionStart", "message": "{}", "user_id": "admin"}
            for index in range(3)
        ]
        self.documents = {
            "tar": b"\x1f\x8b archive", "db": b"SQLite format 3\x00", "html": b"<html>results</html>",
            "pdf": b"%PDF-1.7", "json": b"{}", "export": zipped(),
        }  # fmt: skip
        self.fail = set()
        self.cost = 0.0
        self.__dict__.update(overrides)

    def now(self):
        return self.time

    def sleep(self, seconds):
        self.time += seconds

    def _spend(self, what):
        self.calls.append(what)
        self.time += self.cost
        for pattern in self.fail:
            if pattern in what:
                raise evidence.CaptureError(f"refused {pattern}")

    def admin(self, query, variables):
        self._spend(query)
        if "__type" in query:
            names = re.findall(r'(t\d+): __type\(name: "([^"]+)"\)', query)
            return {
                alias: {"name": name, "fields": [
                    {"name": column, "type": {"kind": "SCALAR", "ofType": None}} for column in COLUMNS[name]
                ] + [{"name": "relation", "type": {"kind": "OBJECT", "ofType": None}}]}
                for alias, name in names
            }  # fmt: skip
        table = re.search(r"rows: (\w+)\(", query).group(1)
        return {"rows": self.rows(table, query, variables)}

    def rows(self, table, query, variables):
        value = variables.get("value") or variables.get("id") or variables.get("event")
        if table == "sequent_backend_election_event":
            return [{
                "id": EVENT, "tenant_id": TENANT, "status": {},
                "presentation": {"language_conf": {"enabled_language_codes": ["en", "es"],
                                                   "default_language_code": "es"}},
                "annotations": {"datafix:voterview_request": '{"psw":"hunter2"}', "kept": "yes"},
            }]  # fmt: skip
        if table == "sequent_backend_election":
            return [{"id": ELECTION, "election_event_id": EVENT, "status": None, "presentation": {}},
                    {"id": "unpublished", "election_event_id": EVENT, "status": None, "presentation": {}}]
        if table == "sequent_backend_area":
            return [{"id": AREA_A, "election_event_id": EVENT, "name": "A"}]
        if table == "sequent_backend_ballot_publication":
            return [{"id": "publication", "election_ids": [ELECTION]}] if self.published else []
        if table == "sequent_backend_ballot_style":
            style = {"election_id": ELECTION, "election_event_id": EVENT, "contests": [], "id": "style"}
            return [
                {"election_id": ELECTION, "area_id": area, "ballot_eml": json.dumps(dict(style, area_id=area))}
                for area in (AREA_B, AREA_A)
            ]
        if table == "sequent_backend_tally_session":
            return [{"id": SESSION, "tenant_id": TENANT, "election_event_id": EVENT,
                     "execution_status": "SUCCESS"}] if self.tallied else []  # fmt: skip
        if table == "sequent_backend_tally_session_execution":
            return [
                {"id": "first", "tally_session_id": SESSION, "results_event_id": None, "current_message_id": 1,
                 "documents": None},
                {"id": "last", "tally_session_id": SESSION, "results_event_id": RESULTS, "current_message_id": 5,
                 "documents": {"sqlite": "db", "xlsx": None}},
            ]  # fmt: skip
        if table == "sequent_backend_results_event":
            return [{"documents": {"tar_gz": "tar", "html": "html", "pdf": "pdf", "json": "json"}}]
        if table.startswith("sequent_backend_results_"):
            return [{"id": f"{table}-row", "results_event_id": value}]
        if query == evidence.TASK_STATUS:
            status = self.export_status.pop(0)
            logs = [{"log_text": "Task started"}]
            if status == "FAILED":
                logs.append({"log_text": "Error: Failed to export election event data: no UUID\n\nStack backtrace:"})
            return [{"execution_status": status, "logs": logs}]
        if table == "sequent_backend_tasks_execution":
            return [{"id": "task", "election_event_id": EVENT, "name": "IMPORT", "execution_status": "SUCCESS",
                     "logs": [{"log_text": f"Authorization: Bearer {JWT}"}]}]  # fmt: skip
        return []

    def as_admin_user(self, role, query, variables):
        self._spend(f"{role} {query}")
        if "listElectoralLog" in query:
            start = variables["offset"]
            page = self.log_entries[start:start + variables["limit"]]
            return {"listElectoralLog": {"items": page, "total": {"aggregate": {"count": len(self.log_entries)}}}}
        if "fetchDocument" in query:
            return {"fetchDocument": {"url": f"http://s3.invalid/{variables['document']}?X-Amz-Signature=x"}}
        if "export_election_event" in query:
            assert variables["options"]["include_voters"] is False
            return {"export_election_event": {"document_id": "export", "task_execution": {"id": "export-task"}}}
        raise AssertionError(query)

    def download(self, url):
        self._spend(url)
        return self.documents[url.rsplit("/", 1)[1].split("?")[0]]


class EvidenceTestCase(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name) / "evidence"
        self.environ = {evidence.ROOT_VARIABLE: str(self.root)}
        patcher = mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "ovcs"})
        patcher.start()
        self.addCleanup(patcher.stop)

    def capture(self, test_id="s1-s1-t1", status="FAIL", source="/battery/tally/a.robot", event=EVENT,
                stack=None):  # fmt: skip
        stack = stack or FakeStack()
        manifest = evidence.capture_case(test_id, f"Case {test_id}", status, source, event, stack, self.environ)
        return manifest, stack

    def read(self, test_id, name):
        return json.loads((self.root / test_id / name).read_text())


class PolicyTests(EvidenceTestCase):
    def test_a_failed_case_captures_everything_with_the_failed_reason(self):
        manifest, _ = self.capture()
        self.assertEqual(manifest["reason"], "failed")
        self.assertEqual(self.read("s1-s1-t1", "evidence.json"), manifest)
        self.assertEqual(
            [entry["file"] for entry in manifest["files"]],
            ["event-logs.json", "electoral-log.json", "tally-results.tar.gz", "tally-results.db",
             "results-report.html", "results-report.pdf", "results-report.json", "election-event-export.zip"],
        )  # fmt: skip
        self.assertEqual(
            [(view["kind"], view["file"]) for view in manifest["views"]],
            [("admin-event", "admin-event.json"), ("voter-ballot", "voter-preview.json"),
             ("admin-tally", "admin-tally.json")],
        )  # fmt: skip
        self.assertEqual(manifest["problems"], [])
        self.assertEqual(manifest["electionEventId"], EVENT)
        self.assertEqual(manifest["product"], "ovcs")
        self.assertFalse((self.root / "s1-s1-t1" / "evidence.json.tmp").exists())
        for entry in manifest["files"] + manifest["views"]:
            self.assertRegex(entry["file"], r"^[A-Za-z0-9._-]{1,120}$")
            self.assertTrue((self.root / "s1-s1-t1" / entry["file"]).is_file())
        with zipfile.ZipFile(self.root / "s1-s1-t1" / "election-event-export.zip") as archive:
            self.assertEqual(archive.namelist(), ["export.json", "publication_files/p/event.json"])

    def test_the_first_passing_case_of_a_suite_file_is_its_story_sample(self):
        first, _ = self.capture("s1-s1-t1", "PASS")
        second, _ = self.capture("s1-s1-t2", "PASS")
        other_file, _ = self.capture("s1-s2-t1", "PASS", source="/battery/tally/b.robot")
        failed_later, _ = self.capture("s1-s1-t3", "FAIL")
        self.assertEqual(first["reason"], "story-sample")
        self.assertIsNone(second)
        self.assertFalse((self.root / "s1-s1-t2").exists())
        self.assertEqual(other_file["reason"], "story-sample")
        self.assertEqual(failed_later["reason"], "failed")

    def test_a_failed_case_does_not_use_up_the_suite_files_story_sample(self):
        self.capture("s1-s1-t1", "FAIL")
        sample, _ = self.capture("s1-s1-t2", "PASS")
        self.assertEqual(sample["reason"], "story-sample")

    def test_nothing_is_captured_without_an_event_or_for_a_skipped_case(self):
        for status, event in (("FAIL", None), ("PASS", ""), ("SKIP", EVENT), ("NOT RUN", EVENT)):
            manifest, stack = self.capture(status=status, event=event)
            self.assertIsNone(manifest)
            self.assertEqual(stack.calls, [])
        self.assertFalse(any(self.root.glob("s*")))
        # A case without an event leaves the suite file's sample to a later case.
        sample, _ = self.capture("s1-s1-t9", "PASS")
        self.assertEqual(sample["reason"], "story-sample")

    def test_capture_is_off_unless_the_lane_names_an_evidence_root(self):
        stack = FakeStack()
        for environ in ({}, {evidence.ROOT_VARIABLE: "  "}):
            self.assertIsNone(evidence.capture_case("s1-t1", "Case", "FAIL", "a.robot", EVENT, stack, environ))
        self.assertEqual(stack.calls, [])
        with mock.patch.dict(os.environ, {evidence.ROOT_VARIABLE: ""}):
            self.assertIsNone(evidence.evidence_root())

    def test_a_second_listener_of_the_same_case_captures_nothing(self):
        self.capture()
        manifest, stack = self.capture()
        self.assertIsNone(manifest)
        self.assertEqual(stack.calls, [])
        sample, _ = self.capture("s1-s1-t2", "PASS")
        again, _ = self.capture("s1-s1-t2", "PASS")
        self.assertEqual(sample["reason"], "story-sample")
        self.assertIsNone(again)

    def test_an_unusable_test_id_is_not_a_directory(self):
        manifest, stack = self.capture(test_id="../escape")
        self.assertIsNone(manifest)
        self.assertEqual(stack.calls, [])

    def test_robot_listener_arguments(self):
        result = SimpleNamespace(id="s1-t4", name="Listener case", status="FAIL")
        data = SimpleNamespace(source=Path("/battery/access/revote-limit.robot"))
        with mock.patch.dict(os.environ, self.environ), \
                mock.patch.object(evidence, "StackServices", lambda: FakeStack()):  # fmt: skip
            manifest = evidence.capture_test(data, result, EVENT)
        self.assertEqual((manifest["test"], manifest["name"]), ("s1-t4", "Listener case"))
        self.assertIsNone(evidence.capture_test(object(), result, EVENT))


class ProblemTests(EvidenceTestCase):
    def test_each_failed_source_is_a_problem_and_the_others_still_run(self):
        stack = FakeStack(fail={"listElectoralLog", "export_election_event"})
        manifest, _ = self.capture(stack=stack)
        self.assertEqual(
            manifest["problems"],
            ["electoral log: refused listElectoralLog", "event export: refused export_election_event"],
        )
        self.assertIn("admin-tally.json", [view["file"] for view in manifest["views"]])
        self.assertIn("results-report.html", [entry["file"] for entry in manifest["files"]])

    def test_a_failed_export_task_and_a_document_that_is_no_zip_are_problems(self):
        manifest, _ = self.capture(stack=FakeStack(export_status=["RUNNING", "FAILED"]))
        self.assertEqual(
            manifest["problems"],
            ["event export: the export task ended FAILED: Error: Failed to export election event data: no UUID"],
        )
        stack = FakeStack()
        stack.documents["export"] = b"not a zip"
        manifest, _ = self.capture("s1-s1-t2", stack=stack)
        self.assertEqual(manifest["problems"], ["event export: the exported document is not a zip archive"])

    def test_capture_keeps_to_its_time_budget(self):
        # Every request takes 7 s: the 60 s run out during the tally documents. The request
        # under way finishes (the stack's own requests time out at the deadline); none starts after.
        manifest, stack = self.capture(stack=FakeStack(cost=7.0))
        self.assertLessEqual(stack.time, evidence.CAPTURE_SECONDS + 7.0)
        skipped = [problem for problem in manifest["problems"] if "used up its 60 s" in problem]
        self.assertTrue(skipped)
        self.assertTrue(manifest["problems"][-1].startswith("event export: skipped"))
        self.assertTrue((self.root / "s1-s1-t1" / "evidence.json").is_file())

    def test_an_export_task_that_does_not_finish_in_time_is_a_problem(self):
        manifest, stack = self.capture(stack=FakeStack(export_status=["RUNNING"] * 100))
        self.assertEqual(manifest["problems"], ["event export: the export task was still RUNNING when the capture's time ran out"])  # noqa: E501
        self.assertLess(stack.time, evidence.CAPTURE_SECONDS)

    def test_files_over_the_size_limits_are_left_out(self):
        stack = FakeStack()
        stack.documents["pdf"] = b"x" * (evidence.FILE_LIMIT + 1)
        stack.documents["db"] = b"y" * 10_000
        stack.documents["export"] = zipped(45_000)
        with mock.patch.object(evidence, "TEST_LIMIT", 60_000):
            manifest, _ = self.capture(stack=stack)
        names = [entry["file"] for entry in manifest["files"]]
        self.assertNotIn("results-report.pdf", names)
        self.assertIn("tally-results.db", names)
        self.assertNotIn("election-event-export.zip", names)
        self.assertTrue(any("results-report.pdf has" in problem and "more than a file may have" in problem
                            for problem in manifest["problems"]))  # fmt: skip
        self.assertTrue(any("more than the case's evidence may still hold" in problem
                            for problem in manifest["problems"]))  # fmt: skip
        self.assertFalse((self.root / "s1-s1-t1" / "results-report.pdf").exists())

    def test_services_that_cannot_start_still_leave_a_manifest(self):
        with mock.patch.object(evidence, "StackServices", side_effect=KeyError("HASURA_ENDPOINT")):
            manifest = evidence.capture_case("s1-t1", "Case", "FAIL", "a.robot", EVENT, environ=self.environ)
        self.assertEqual(manifest["problems"], ["capture: KeyError: 'HASURA_ENDPOINT'"])
        self.assertEqual((manifest["files"], manifest["views"]), ([], []))

    def test_an_unwritable_root_never_raises(self):
        blocked = self.root.parent / "blocked"
        blocked.write_text("a file, not a directory")
        environ = {evidence.ROOT_VARIABLE: str(blocked)}
        self.assertIsNone(evidence.capture_case("s1-t1", "Case", "FAIL", "a.robot", EVENT, FakeStack(), environ))

    def test_an_untallied_unpublished_event_has_only_its_event_view_logs_and_export(self):
        manifest, _ = self.capture(stack=FakeStack(tallied=False, published=False))
        self.assertEqual([view["kind"] for view in manifest["views"]], ["admin-event"])
        self.assertEqual(
            [entry["kind"] for entry in manifest["files"]], ["event-log", "electoral-log", "event-export"]
        )
        self.assertEqual(manifest["problems"], [])

    def test_a_long_electoral_log_is_read_page_by_page(self):
        entries = [{"id": index, "statement_kind": "K", "message": "m", "user_id": "u"} for index in range(1203)]
        self.capture(stack=FakeStack(log_entries=entries))
        log = self.read("s1-s1-t1", "electoral-log.json")
        self.assertEqual((log["total"], len(log["items"])), (1203, 1203))
        self.assertEqual([item["id"] for item in log["items"]], list(range(1203)))


class ViewTests(EvidenceTestCase):
    def test_the_admin_views_have_the_contract_shape_and_table_columns(self):
        self.capture()
        event = self.read("s1-s1-t1", "admin-event.json")
        self.assertEqual(
            list(event),
            ["version", "tenantId", "electionEvent", "elections", "contests", "candidates", "areas", "areaContests"],
        )
        self.assertEqual((event["version"], event["tenantId"], event["electionEvent"]["id"]), (1, TENANT, EVENT))
        self.assertNotIn("relation", event["electionEvent"])
        tally = self.read("s1-s1-t1", "admin-tally.json")
        self.assertEqual(
            list(tally), ["version", "tenantId", "electionEventId", "tallySession", "executions", "results"]
        )
        self.assertEqual(
            list(tally["results"]),
            ["elections", "contests", "candidates", "areas", "areaContests", "areaCandidates"],
        )
        self.assertEqual(tally["results"]["areaCandidates"][0]["results_event_id"], RESULTS)
        self.assertEqual([row["id"] for row in tally["executions"]], ["first", "last"])

    def test_the_voter_preview_is_a_show_message_for_one_area(self):
        self.capture()
        message = self.read("s1-s1-t1", "voter-preview.json")
        self.assertEqual(
            {key: message[key] for key in ("protocol", "version", "type", "screen", "channel")},
            {"protocol": "sequent.voter-preview", "version": 2, "type": "show", "screen": "start",
             "channel": "online"},
        )  # fmt: skip
        # Both areas have one style: the lower id wins.
        self.assertEqual((message["areaId"], message["electionId"]), (AREA_A, ELECTION))
        self.assertEqual((message["language"], message["languages"]), ("es", ["en", "es"]))
        document = message["document"]
        self.assertEqual(sorted(document), ["ballot_styles", "documents", "election_event", "elections",
                                            "support_materials"])  # fmt: skip
        self.assertEqual([style["area_id"] for style in document["ballot_styles"]], [AREA_A])
        # Only the published elections, opened as the publication preview opens them.
        self.assertEqual([(e["id"], e["status"]) for e in document["elections"]], [(ELECTION, {"voting_status": "OPEN"})])
        self.assertEqual(document["election_event"]["id"], EVENT)

    def test_preview_area_and_languages(self):
        styles = [{"area_id": "b"}, {"area_id": "c"}, {"area_id": "c"}, {"area_id": "a"}]
        self.assertEqual(evidence.preview_area(styles), "c")
        self.assertEqual(evidence.languages_of({"presentation": None}), ("en", ["en"]))
        self.assertEqual(
            evidence.languages_of({"presentation": {"language_conf": {"default_language_code": "fr"}}}),
            ("fr", ["fr"]),
        )
        self.assertEqual(
            evidence.languages_of({"presentation": {"language_conf": {
                "enabled_language_codes": ["en", "es"], "default_language_code": "cat"}}}),
            ("en", ["en", "es"]),
        )  # fmt: skip


class SecretTests(EvidenceTestCase):
    def test_no_evidence_file_carries_a_credential(self):
        with mock.patch.dict(os.environ, {"ADMIN_PASSWORD": "synthetic-admin-password"}):
            stack = FakeStack()
            stack.log_entries[0]["message"] = "login synthetic-admin-password"
            self.capture(stack=stack)
        texts = {path.name: path.read_text(errors="replace") for path in (self.root / "s1-s1-t1").iterdir()}
        for name, text in texts.items():
            for secret in ("hunter2", "datafix:", JWT, "synthetic-admin-password", "X-Amz-Signature", "signing_key"):
                self.assertNotIn(secret, text, name)
        self.assertIn("<redacted token>", texts["event-logs.json"])
        self.assertEqual(self.read("s1-s1-t1", "admin-event.json")["electionEvent"]["annotations"], {"kept": "yes"})

    def test_sanitize(self):
        pem = "-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----"
        value = {
            "client_secret": "abc", "password": {"value": "p"}, "token_count": 0, "is_secret": True,
            "empty_token": None, "randomness": [1], "datafix:id": "x", "nested": [{"api_key": "k"}, pem],
            "public_key": "pub",
        }  # fmt: skip
        self.assertEqual(
            evidence.sanitize(value),
            {"client_secret": "<redacted>", "password": "<redacted>", "token_count": "<redacted>",
             "is_secret": True, "empty_token": None, "nested": [{"api_key": "<redacted>"}, "<redacted>"],
             "public_key": "pub"},
        )  # fmt: skip

    def test_problems_carry_no_token(self):
        capture = evidence.Capture(self.root, FakeStack())
        capture.problem("electoral log", evidence.CaptureError(f"Hasura answered: Bearer {JWT} refused"))
        self.assertEqual(capture.problems, ["electoral log: Hasura answered: Bearer <redacted token> refused"])


    def test_the_export_zip_leaves_out_the_protocol_manager_keys(self):
        manifest, _ = self.capture()
        export = next(entry for entry in manifest["files"] if entry["kind"] == "event-export")
        self.assertEqual(export["label"], "Election event export without the protocol manager keys")
        with zipfile.ZipFile(self.root / "s1-s1-t1" / "election-event-export.zip") as archive:
            self.assertIsNone(archive.testzip())
            self.assertEqual(archive.namelist(), ["export.json", "publication_files/p/event.json"])
            self.assertEqual(archive.getinfo("publication_files/p/event.json").compress_type, zipfile.ZIP_DEFLATED)
        self.assertNotIn(b"signing_key", (self.root / "s1-s1-t1" / "election-event-export.zip").read_bytes())
        plain = io.BytesIO()
        with zipfile.ZipFile(plain, "w") as archive:
            archive.writestr("export.json", "{}")
        self.assertEqual(evidence.without_secret_members(plain.getvalue()), (plain.getvalue(), []))

    def test_the_tally_archive_is_named_by_its_bytes(self):
        self.assertEqual(evidence.archive_type("tally-results.tar.gz", "application/gzip", b"\x1f\x8b..."),
                         ("tally-results.tar.gz", "application/gzip"))
        self.assertEqual(evidence.archive_type("tally-results.tar.gz", "application/gzip", b"output/"),
                         ("tally-results.tar", "application/x-tar"))
        self.assertEqual(evidence.archive_type("results-report.pdf", "application/pdf", b"%PDF"),
                         ("results-report.pdf", "application/pdf"))
        stack = FakeStack()
        stack.documents["tar"] = b"output/" + bytes(600)
        manifest, _ = self.capture(stack=stack)
        archive = next(entry for entry in manifest["files"] if entry["label"] == "Tally results archive")
        self.assertEqual((archive["file"], archive["mediaType"]), ("tally-results.tar", "application/x-tar"))


class ProductTests(EvidenceTestCase):
    def test_release_10_1_captures_the_same_files_and_names_its_product(self):
        with mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "release-10.1"}):
            manifest, stack = self.capture()
        self.assertEqual(manifest["product"], "release-10.1")
        self.assertEqual(manifest["problems"], [])
        self.assertEqual(len(manifest["views"]), 3)
        self.assertTrue(any(call.startswith("admin-user ") and "listElectoralLog" in call for call in stack.calls))


if __name__ == "__main__":
    unittest.main()
