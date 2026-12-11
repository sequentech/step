# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The results publication source: the newest execution of a tally whose post-tally task is done."""

import unittest
from unittest import mock

from scripts.e2e.robot.battery.election import ElectionStack
from scripts.e2e.robot.battery.election.ElectionStack import (
    _newest,
    _post_tally_settled,
    _redact,
)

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


if __name__ == "__main__":
    unittest.main()
