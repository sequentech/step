# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""ElectionRules keeps its working files under the run root and removes them when a case ends."""

import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from scripts.e2e.journeys import scratch
from scripts.e2e.robot.battery.election.ElectionRules import ElectionRules


class WorkingDirectoryTests(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.root = Path(root.name)
        patch = mock.patch.dict(os.environ, {scratch.ROOT_VARIABLE: root.name})
        patch.start()
        self.addCleanup(patch.stop)

    def test_the_directory_is_made_under_the_run_root(self):
        rules = ElectionRules()
        rules.council_contest()
        self.assertEqual(Path(rules.directory).parent, self.root)
        self.assertTrue(Path(rules.directory).name.startswith("battery-rules-"))

    def test_a_passing_case_removes_its_directory(self):
        rules = ElectionRules()
        rules.council_contest()
        directory = Path(rules.directory)
        (directory / "result.json").write_text("{}")
        rules._end_test(None, mock.Mock(passed=True))
        self.assertFalse(directory.exists())
        self.assertIsNone(rules.directory)

    def test_a_failing_case_removes_its_directory(self):
        rules = ElectionRules()
        rules.council_contest()
        directory = Path(rules.directory)
        rules._end_test(None, mock.Mock(passed=False))
        self.assertFalse(directory.exists())

    def test_a_second_contest_in_one_case_replaces_the_first_directory(self):
        rules = ElectionRules()
        rules.council_contest()
        first = Path(rules.directory)
        rules.council_contest()
        self.assertFalse(first.exists())
        self.assertEqual(list(self.root.iterdir()), [Path(rules.directory)])
        rules._end_test(None, mock.Mock(passed=True))
        self.assertEqual(list(self.root.iterdir()), [])

    def test_a_case_that_made_no_directory_ends_cleanly(self):
        rules = ElectionRules()
        rules._end_test(None, mock.Mock(passed=True))
        self.assertIsNone(rules.directory)


if __name__ == "__main__":
    unittest.main()
