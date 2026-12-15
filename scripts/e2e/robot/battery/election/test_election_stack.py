# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""ElectionStack helpers: the results publication source, the failed import step and election schedules."""

import json
import os
import shutil
import sqlite3
import tempfile
from pathlib import Path
import unittest
from unittest import mock

from scripts.e2e.robot.battery.common.BatteryElection import Outcome
from scripts.e2e.robot.battery.election import ElectionStack
from scripts.e2e.robot.battery.election.ElectionStack import (
    _newest,
    _post_tally_settled,
    _redact,
)

OVCS = {"STEP_E2E_PRODUCT": "ovcs"}
RELEASE = {"STEP_E2E_PRODUCT": "release-10.1"}


def on_product(test, environment):
    patch = mock.patch.dict(os.environ, environment)
    patch.start()
    test.addCleanup(patch.stop)


SESSION = "0d6c1b5e-2f3a-4c1d-9e8f-7a6b5c4d3e2f"
RESULTS = "5b4a3c2d-1e0f-4a9b-8c7d-6e5f4a3b2c1d"
FIRST = {"id": "9a000000-0000-4000-8000-000000000001", "created_at": "2026-12-11T17:27:58.4+00:00",
         "current_message_id": 12, "results_event_id": RESULTS}  # fmt: skip
POST_TALLY = {"id": "1b000000-0000-4000-8000-000000000002", "created_at": "2026-12-11T17:28:03.051234+00:00",
              "current_message_id": 12, "results_event_id": RESULTS}  # fmt: skip


def session(status="SUCCESS", completed=True, post_task=True):
    return {"id": SESSION, "created_at": "2026-12-11T17:20:00+00:00", "tally_type": "ELECTORAL_RESULTS",
            "execution_status": status, "is_execution_completed": completed,
            "annotations": {"is_post_task_completed": post_task}}  # fmt: skip


class CurrentExecutionTests(unittest.TestCase):
    def test_the_post_tally_execution_sharing_the_message_id_is_current(self):
        self.assertEqual(_newest([FIRST, POST_TALLY])["id"], POST_TALLY["id"])
        self.assertEqual(_newest([POST_TALLY, FIRST])["id"], POST_TALLY["id"])

    def test_fractional_seconds_of_different_length_compare_as_times(self):
        earlier = dict(FIRST, created_at="2026-12-11T17:28:03.9+00:00")
        later = dict(POST_TALLY, created_at="2026-12-11T17:28:03.95+00:00")
        self.assertEqual(_newest([later, earlier])["id"], POST_TALLY["id"])

    def test_equal_creation_times_fall_back_to_the_larger_id(self):
        same = "2026-12-11T17:28:03+00:00"
        small = dict(POST_TALLY, created_at=same)
        large = dict(FIRST, created_at=same)
        self.assertEqual(_newest([small, large])["id"], FIRST["id"])

    def test_no_execution_is_an_error(self):
        with self.assertRaises(AssertionError):
            _newest([])


class SettledTests(unittest.TestCase):
    def test_a_success_whose_post_tally_task_is_pending_is_not_settled(self):
        self.assertFalse(_post_tally_settled(session(post_task=False)))

    def test_a_running_tally_is_not_settled(self):
        self.assertFalse(_post_tally_settled(session(status="IN_PROGRESS", completed=False, post_task=False)))

    def test_a_completed_tally_without_the_post_task_flag_is_not_settled(self):
        bare = dict(session(), annotations={})
        self.assertFalse(_post_tally_settled(bare))

    def test_a_success_with_its_post_tally_task_done_is_settled(self):
        self.assertTrue(_post_tally_settled(session()))


class SourceTests(unittest.TestCase):
    def stack(self, reads):
        stack = ElectionStack.ElectionStack()
        election = mock.Mock(event="event")
        election.admin.query.side_effect = reads

        def wait_until(description, condition, timeout, interval):
            while not condition():
                pass

        election.client.wait_until.side_effect = wait_until
        patch = mock.patch.object(ElectionStack.ElectionStack, "election", new_callable=mock.PropertyMock,
                                  return_value=election)  # fmt: skip
        patch.start()
        self.addCleanup(patch.stop)
        return stack, election

    def test_the_source_waits_for_the_post_tally_task_and_then_offers_its_execution(self):
        stack, election = self.stack([
            {"sessions": [session(post_task=False)]},
            {"sessions": [session(post_task=False)]},
            {"sessions": [session()]},
            {"rows": [FIRST, POST_TALLY]},
        ])  # fmt: skip
        chosen_session, execution = stack._tally_source()
        self.assertEqual(chosen_session["id"], SESSION)
        self.assertEqual(execution["id"], POST_TALLY["id"])
        self.assertEqual(election.admin.query.call_count, 4)

    def test_an_initialization_report_session_is_not_a_source(self):
        report = dict(session(), id="2c000000-0000-4000-8000-000000000003", tally_type="INITIALIZATION_REPORT",
                      created_at="2026-12-11T17:30:00+00:00")  # fmt: skip
        stack, _ = self.stack([{"sessions": [report, session()]}, {"rows": [FIRST]}])
        chosen_session, _ = stack._tally_source()
        self.assertEqual(chosen_session["id"], SESSION)


class RedactionTests(unittest.TestCase):
    def test_tokens_and_secrets_are_not_reported(self):
        text = "Error! Bearer eyJhbGciOi.eyJzdWIiOi.c2lnbmF0dXJl password: hunter2 refused"
        redacted = _redact(text)
        self.assertNotIn("eyJ", redacted)
        self.assertNotIn("hunter2", redacted)
        self.assertIn("refused", redacted)


class FailedImportStepTests(unittest.TestCase):
    """windmill keeps the cause under the failed step (services/import/import_election_event.rs:2994)."""

    def stack(self, message, code="import-refused"):
        stack = ElectionStack.ElectionStack()
        election = mock.Mock(last_outcome=Outcome("Import", False, code, message))
        patch = mock.patch.object(ElectionStack.ElectionStack, "election", new_callable=mock.PropertyMock,
                                  return_value=election)  # fmt: skip
        patch.start()
        self.addCleanup(patch.stop)
        return stack

    CHAIN = ("Error processing election event document: Error processing election event file: "
             "Error inserting election: unknown variant `sometimes`")  # fmt: skip

    def test_the_step_is_found_with_its_cause_after_it(self):
        self.stack(self.CHAIN).failed_step("Error inserting election")

    def test_another_step_is_not_found(self):
        with self.assertRaises(AssertionError):
            self.stack(self.CHAIN).failed_step("Error inserting contest")

    def test_a_step_that_only_starts_the_named_one_is_not_found(self):
        with self.assertRaises(AssertionError):
            self.stack(self.CHAIN).failed_step("Error inserting elect")

    def test_a_step_at_the_end_of_the_line_is_found(self):
        self.stack("Error processing election event file: Error inserting contest").failed_step("Error inserting contest")

    def test_a_case_without_a_refused_import_fails(self):
        with self.assertRaises(AssertionError):
            self.stack(self.CHAIN, code="").failed_step("Error inserting election")


class ScheduleTests(unittest.TestCase):
    """The election date form's action (admin-portal/src/queries/ManageElectionDates.ts)."""

    def stack(self, answer):
        stack = ElectionStack.ElectionStack()
        election = mock.Mock(event="event-id", election="election-id")
        hasura = election.client.Hasura.return_value
        hasura.query.return_value = {"manage_election_dates": answer}
        election.bootstrap.admin_token.return_value = "token"
        patch = mock.patch.object(ElectionStack.ElectionStack, "election", new_callable=mock.PropertyMock,
                                  return_value=election)  # fmt: skip
        patch.start()
        self.addCleanup(patch.stop)
        return stack, election, hasura

    def test_the_wall_time_is_sent_without_a_zone_for_the_election(self):
        stack, election, hasura = self.stack({"error_msg": None, "scheduled_date": "2027-06-15T05:00:00Z"})
        stack.schedule_voting_start("2027-06-15T09:00")
        election.client.Hasura.assert_called_once_with(token="token")
        variables = hasura.query.call_args[0][1]
        self.assertEqual(variables, {
            "event": "event-id", "election": "election-id", "local": "2027-06-15T09:00",
            "processor": "START_VOTING_PERIOD", "channels": ["ONLINE"],
        })  # fmt: skip
        self.assertNotIn("time_zone", hasura.query.call_args[0][0])
        self.assertEqual(stack.scheduled_date, "2027-06-15T05:00:00Z")

    def test_a_refused_date_fails_with_the_reason(self):
        stack, _, _ = self.stack({"error_msg": "Unknown timezone: Mars/Base", "scheduled_date": None})
        with self.assertRaisesRegex(AssertionError, "Unknown timezone: Mars/Base"):
            stack.schedule_voting_start("2027-06-15T09:00")

    def test_the_stored_instant_and_zone_are_compared_exactly(self):
        stack, election, _ = self.stack({"error_msg": None, "scheduled_date": "2027-06-15T05:00:00Z"})
        stack.schedule_voting_start("2027-06-15T09:00")
        election.admin.query.return_value = {"rows": [
            {"event_processor": "START_VOTING_PERIOD", "event_payload": {"election_id": "other"},
             "cron_config": {"timezone": "UTC", "scheduled_date": "2027-06-15T09:00:00Z"}},
            {"event_processor": "START_VOTING_PERIOD", "event_payload": {"election_id": "election-id"},
             "cron_config": {"timezone": "Asia/Dubai", "scheduled_date": "2027-06-15T05:00:00Z",
                             "local": "2027-06-15T09:00"}},
        ]}  # fmt: skip
        stack.stored_voting_start("2027-06-15T05:00:00Z", "Asia/Dubai")
        with self.assertRaises(AssertionError):
            stack.stored_voting_start("2027-06-15T05:00:00Z", "Asia/Kolkata")
        with self.assertRaises(AssertionError):
            stack.stored_voting_start("2027-06-15T03:30:00Z", "Asia/Dubai")


if __name__ == "__main__":
    unittest.main()


class KeysCeremonyKeyTests(unittest.TestCase):
    """The published ballot style takes its key from the election's keys ceremony
    (windmill services/ballot_styles/ballot_style.rs:135-147)."""

    def setUp(self):
        on_product(self, OVCS)

    def stack(self, ceremony_key, styles):
        stack = ElectionStack.ElectionStack()
        election = mock.Mock(event="event-id", election="election-id")
        election.stored.return_value = "ceremony-id"
        election.admin.query.return_value = {"rows": [{"id": "ceremony-id", "status": {"public_key": ceremony_key}}]}
        election.published_style.return_value = styles
        patch = mock.patch.object(ElectionStack.ElectionStack, "election", new_callable=mock.PropertyMock,
                                  return_value=election)  # fmt: skip
        patch.start()
        self.addCleanup(patch.stop)
        return stack, election

    @staticmethod
    def style(key, ceremony, demo=False):
        return {"election_id": "election-id", "area_id": "area",
                "public_key": {"public_key": key, "is_demo": demo, "keys_ceremony_id": ceremony}}

    def test_the_ceremony_key_and_id_pass(self):
        stack, election = self.stack("KEY", self.style("KEY", "ceremony-id"))
        stack.published_key_is_ceremony_key()
        election.stored.assert_called_once_with("election", "keys_ceremony_id")
        self.assertEqual(election.admin.query.call_args[0][1], {"ceremony": "ceremony-id"})

    def test_another_key_fails(self):
        stack, _ = self.stack("KEY", self.style("OTHER", "ceremony-id"))
        with self.assertRaises(AssertionError):
            stack.published_key_is_ceremony_key()

    def test_a_demo_key_fails(self):
        stack, _ = self.stack("KEY", self.style("KEY", "ceremony-id", demo=True))
        with self.assertRaises(AssertionError):
            stack.published_key_is_ceremony_key()

    def test_another_ceremony_fails(self):
        stack, _ = self.stack("KEY", self.style("KEY", "other-ceremony"))
        with self.assertRaises(AssertionError):
            stack.published_key_is_ceremony_key()

    def test_an_election_without_a_ceremony_fails(self):
        stack, election = self.stack("KEY", self.style("KEY", None))
        election.stored.return_value = None
        with self.assertRaises(AssertionError):
            stack.published_key_is_ceremony_key()


class TallyResultsDatabaseTests(unittest.TestCase):
    """The tally results database post_tally uploads (windmill tasks/post_tally.rs:393-435)."""

    def election(self, executions, rows):
        directory = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, directory)
        election = mock.Mock(event="event-id")
        election.cli.directory = directory
        election.admin.query.return_value = {"rows": executions}
        source = directory / "source.db"
        with sqlite3.connect(source) as database:
            database.execute("CREATE TABLE election (id TEXT, is_kiosk BOOLEAN, presentation TEXT)")
            database.executemany("INSERT INTO election VALUES (?, ?, ?)", rows)
        election.client.Hasura.return_value.query.side_effect = lambda query, variables: {
            "fetchDocument": {"url": f"http://storage/{variables['document']}"}}
        election.client.http_get.return_value = mock.Mock(status=200, body=source.read_bytes())
        return election

    def fetched(self, election):
        """The document fetchDocument was asked for, with the case's event."""
        variables = election.client.Hasura.return_value.query.call_args[0][1]
        self.assertEqual(variables["event"], "event-id")
        self.assertEqual(election.client.Hasura.call_args[1]["role"], "document-download")
        return variables["document"]

    def test_the_latest_execution_database_rows_are_returned_as_dicts(self):
        election = self.election([{"documents": {"sqlite": "doc-new"}}, {"documents": {"sqlite": "doc-old"}}],
                                 [("e1", 1, '{"tally": "always-allow"}')])  # fmt: skip
        rows = ElectionStack.tally_results_database_rows(election, "election")
        self.assertEqual(rows, [{"id": "e1", "is_kiosk": 1, "presentation": '{"tally": "always-allow"}'}])
        self.assertEqual(self.fetched(election), "doc-new")
        election.client.http_get.assert_called_once_with("http://storage/doc-new")
        self.assertEqual(election.admin.query.call_args[0][1], {"event": "event-id"})

    def test_a_failed_download_fails(self):
        election = self.election([{"documents": {"sqlite": "doc"}}], [])
        election.client.http_get.return_value = mock.Mock(status=404, body=b"")
        with self.assertRaisesRegex(AssertionError, "HTTP 404"):
            ElectionStack.tally_results_database_rows(election, "election")

    def test_executions_without_a_database_are_skipped(self):
        election = self.election([{"documents": None}, {"documents": {"xlsx": "x"}}, {"documents": {"sqlite": "doc"}}],
                                 [("e1", 0, None)])  # fmt: skip
        ElectionStack.tally_results_database_rows(election, "election")
        self.assertEqual(self.fetched(election), "doc")

    def test_no_database_fails(self):
        election = self.election([{"documents": {"xlsx": "x"}}], [])
        with self.assertRaisesRegex(AssertionError, "tally results database"):
            ElectionStack.tally_results_database_rows(election, "election")

    def test_an_unknown_table_is_refused(self):
        election = self.election([{"documents": {"sqlite": "doc"}}], [])
        with self.assertRaises(ValueError):
            ElectionStack.tally_results_database_rows(election, "election; DROP TABLE election")



class InitializationReportTests(unittest.TestCase):
    """An initialization report is a tally of type INITIALIZATION_REPORT (step-cli start-tally)."""

    def test_the_report_tally_is_started_and_awaited(self):
        stack = ElectionStack.ElectionStack()
        election = mock.Mock(event="event-id")
        election.step.return_value = (0, "Tally session created: session-id")
        election.client.StepCli.last_id.return_value = "session-id"
        patch = mock.patch.object(ElectionStack.ElectionStack, "election", new_callable=mock.PropertyMock,
                                  return_value=election)  # fmt: skip
        patch.start()
        self.addCleanup(patch.stop)
        stack.initialization_report()
        election.step.assert_called_once_with("start-tally", "--election-event-id", "event-id",
                                              "--tally-type", "INITIALIZATION_REPORT")  # fmt: skip
        election.client.StepCli.last_id.assert_called_once_with("Tally session created: session-id")
        election.completed.assert_called_once_with("sequent_backend_tally_session", "session-id",
                                                   "Initialization report", 900)  # fmt: skip
        election.wait_for_ballot_box_seals.assert_not_called()


class TallyResultsDatabaseCarryTests(unittest.TestCase):
    """The tally results database row must hold the stored value, JSON text parsed."""

    def stack(self, rows, stored):
        stack = ElectionStack.ElectionStack()
        election = mock.Mock(event="event-id", election="election-id", contest="contest-id")
        election.stored.side_effect = lambda owner, path: stored[path]
        patch = mock.patch.object(ElectionStack.ElectionStack, "election", new_callable=mock.PropertyMock,
                                  return_value=election)  # fmt: skip
        patch.start()
        self.addCleanup(patch.stop)
        rows_patch = mock.patch.object(ElectionStack, "tally_results_database_rows", return_value=rows)
        self.rows = rows_patch.start()
        self.addCleanup(rows_patch.stop)
        return stack, election

    def test_a_nested_json_key_and_a_boolean_match(self):
        stack, election = self.stack(
            [{"id": "other", "presentation": "{}", "is_kiosk": 0},
             {"id": "election-id", "presentation": '{"tally": "always-allow"}', "is_kiosk": 1}],
            {"presentation.tally": "always-allow", "is_kiosk": True})  # fmt: skip
        stack.results_database_carries("election", "presentation.tally")
        stack.results_database_carries("election", "is_kiosk")
        self.rows.assert_called_with(election, "election")

    def test_a_different_value_fails(self):
        stack, _ = self.stack([{"id": "contest-id", "is_active": 1}], {"is_active": False})
        with self.assertRaises(AssertionError):
            stack.results_database_carries("contest", "is_active")

    def test_an_absent_stored_value_fails(self):
        stack, _ = self.stack([{"id": "election-id", "eml": None}], {"eml": None})
        with self.assertRaisesRegex(AssertionError, "no stored"):
            stack.results_database_carries("election", "eml")

    def test_a_missing_row_fails(self):
        stack, _ = self.stack([{"id": "other", "eml": "x"}], {"eml": "x"})
        with self.assertRaises(AssertionError):
            stack.results_database_carries("election", "eml")


class RefusedImportProblemTests(unittest.TestCase):
    """A refused import check stores its whole report, warnings included, in the failed
    task's annotations (windmill services/tasks_execution.rs:633-658)."""

    def stack(self, problems):
        stack = ElectionStack.ElectionStack()
        election = mock.Mock()
        election.client.TENANT_ID = "tenant-id"
        election.last_outcome = Outcome("Import", False, "import-refused", "")
        election.admin.query.return_value = {"rows": [{"annotations": {"problems": problems}}]}
        patch = mock.patch.object(ElectionStack.ElectionStack, "election", new_callable=mock.PropertyMock,
                                  return_value=election)  # fmt: skip
        patch.start()
        self.addCleanup(patch.stop)
        return stack, election

    WARNING = {"severity": "warning", "code": "invalid_value", "path": "elections[0].spoil_ballot_option",
               "message": "m", "id": "election.spoil-without-revote"}  # fmt: skip

    def test_a_listed_warning_passes_and_its_absence_fails(self):
        stack, election = self.stack([self.WARNING])
        stack.refusal_lists_warning("election.spoil-without-revote", "elections[0].spoil_ballot_option")
        with self.assertRaises(AssertionError):
            stack.refusal_lists_no_warning("election.spoil-without-revote")
        self.assertEqual(election.admin.query.call_args[0][1], {"tenant": "tenant-id"})

    def test_an_error_with_the_same_id_is_not_a_warning(self):
        stack, _ = self.stack([dict(self.WARNING, severity="error")])
        with self.assertRaises(AssertionError):
            stack.refusal_lists_warning("election.spoil-without-revote", "elections[0].spoil_ballot_option")
        stack.refusal_lists_no_warning("election.spoil-without-revote")

    def test_another_path_fails(self):
        stack, _ = self.stack([self.WARNING])
        with self.assertRaises(AssertionError):
            stack.refusal_lists_warning("election.spoil-without-revote", "elections[1].spoil_ballot_option")

    def test_it_needs_a_refused_import(self):
        stack, election = self.stack([self.WARNING])
        election.last_outcome = None
        with self.assertRaises(AssertionError):
            stack.refusal_lists_warning("election.spoil-without-revote", "elections[0].spoil_ballot_option")


class ReleaseKeysCeremonyKeyTests(KeysCeremonyKeyTests):
    """Release 10.1 publishes the ceremony key without the ceremony id (sequent-core ballot.rs:82-85)."""

    def setUp(self):
        on_product(self, RELEASE)

    @staticmethod
    def style(key, ceremony, demo=False):
        public_key = {"public_key": key, "is_demo": demo}
        if ceremony is not None:
            public_key["keys_ceremony_id"] = ceremony
        return {"election_id": "election-id", "area_id": "area", "public_key": public_key}

    def test_the_ceremony_key_without_an_id_passes(self):
        stack, _ = self.stack("KEY", self.style("KEY", None))
        stack.published_key_is_ceremony_key()

    def test_another_ceremony_fails(self):
        """No ceremony id is published on release 10.1, so none is compared."""
        stack, _ = self.stack("KEY", self.style("KEY", "other-ceremony"))
        stack.published_key_is_ceremony_key()


class StackConfigurationTests(unittest.TestCase):
    """stack-events.json: shared settings plus the product's own under `products`."""

    def test_ovcs_adds_its_time_zones_and_layouts(self):
        on_product(self, OVCS)
        north = ElectionStack.stack_configuration("published-north")
        self.assertNotIn("products", north)
        self.assertEqual(north["event"]["presentation.timezones"]["primary"], "UTC")
        self.assertEqual(north["election"]["presentation.timezone"], "Asia/Dubai")
        self.assertEqual(north["election"]["presentation.tally"], "always-allow")
        self.assertEqual(north["contest"]["presentation.candidates_layout"], "paper-grid")
        self.assertEqual(north["contest"]["external_id"], "north-seat-2026")
        self.assertNotIn("alias", north["slates"])
        south = ElectionStack.stack_configuration("published-south")
        self.assertEqual(south["contest"]["presentation.candidates_layout"], "list")

    def test_release_adds_its_slate_fields_and_no_ovcs_policy(self):
        on_product(self, RELEASE)
        north = ElectionStack.stack_configuration("published-north")
        self.assertNotIn("products", north)
        self.assertNotIn("event", north)
        self.assertNotIn("presentation.timezone", north["election"])
        self.assertNotIn("presentation.planned_voting_close", north["election"])
        self.assertNotIn("presentation.candidates_layout", north["contest"])
        self.assertEqual(north["election"]["presentation.tally"], "always-allow")
        slate = json.loads(north["slates"])["slates"][0]
        self.assertEqual((slate["alias"], slate["external_id"]), ("Blue", "blue-2026"))
        self.assertTrue(north["publish"])

    def test_every_configuration_is_known_to_both_products(self):
        names = json.loads(ElectionStack.STACK_EVENTS.read_text())
        self.assertIn("tallied-north", names)
        for environment in (OVCS, RELEASE):
            with mock.patch.dict(os.environ, environment):
                for name in names:
                    configured = ElectionStack.stack_configuration(name)
                    self.assertNotIn("products", configured)
                    self.assertLessEqual(set(configured), {"publish", "tally", "event", "election", "contest", "area", "slates"})

    def test_a_product_setting_replaces_the_shared_one(self):
        on_product(self, OVCS)
        text = json.dumps({"x": {"election": {"a": 1, "b": 2}, "slates": "shared",
                                 "products": {"ovcs": {"election": {"b": 3}, "slates": "mine"},
                                              "release-10.1": {"election": {"c": 4}}}}})  # fmt: skip
        with mock.patch.object(ElectionStack, "STACK_EVENTS", mock.Mock(read_text=lambda: text)):
            self.assertEqual(ElectionStack.stack_configuration("x"), {"election": {"a": 1, "b": 3}, "slates": "mine"})


class ProductRefusalTests(unittest.TestCase):
    """Import refusals whose wording differs by product (windmill import_election_event.rs:2087)."""

    def stack(self, code="import-refused"):
        stack = ElectionStack.ElectionStack()
        election = mock.Mock(last_outcome=Outcome("Import", False, code, "message"))
        patch = mock.patch.object(ElectionStack.ElectionStack, "election", new_callable=mock.PropertyMock,
                                  return_value=election)  # fmt: skip
        patch.start()
        self.addCleanup(patch.stop)
        return stack, election

    def test_the_slate_import_check_message_follows_the_product(self):
        for environment, reason in (
            (OVCS, "Error checking import: The election event bundle cannot be imported"),
            (RELEASE, "Error checking import: Invalid slate configuration"),
        ):
            with mock.patch.dict(os.environ, environment):
                stack, election = self.stack()
                stack.import_check_refuses_slates()
                election.import_refusal_reports.assert_called_once_with(reason)


class SealPolicyTests(unittest.TestCase):
    """Only OVCS seals ballot boxes; release 10.1 imports no seal policy."""

    def stack(self):
        stack = ElectionStack.ElectionStack()
        election = mock.Mock()
        patch = mock.patch.object(ElectionStack.ElectionStack, "election", new_callable=mock.PropertyMock,
                                  return_value=election)  # fmt: skip
        patch.start()
        self.addCleanup(patch.stop)
        return stack, election

    def test_ovcs_sets_do_not_seal(self):
        on_product(self, OVCS)
        stack, election = self.stack()
        stack.event_without_seals()
        election.set_fixture_setting.assert_called_once_with(
            "event", "presentation.ballot_box_seal_policy", '"do-not-seal"'
        )

    def test_release_sets_nothing(self):
        on_product(self, RELEASE)
        stack, election = self.stack()
        stack.event_without_seals()
        election.set_fixture_setting.assert_not_called()
