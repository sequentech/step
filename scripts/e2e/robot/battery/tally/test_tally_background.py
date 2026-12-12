# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The seeded background chooser of the cross-background tally scenario."""

import re
import unittest
from pathlib import Path

from scripts.e2e.robot.battery.tally import tally_background as chooser

SUITE = Path(__file__).with_name("background_stack.robot")


class BackgroundTests(unittest.TestCase):
    def test_the_same_seed_always_gives_the_same_background(self):
        for seed in (1, 2, 4711):
            self.assertEqual(chooser.background(seed), chooser.background(seed))
            self.assertEqual(chooser.background(seed), chooser.background(str(seed)))

    def test_each_setting_takes_one_of_its_declared_levels(self):
        levels = dict(chooser.BACKGROUND)
        for seed in range(50):
            chosen = chooser.background(seed)
            self.assertEqual(list(chosen), [path for path, _ in chooser.BACKGROUND])
            for path, value in chosen.items():
                self.assertIn(value, levels[path])

    def test_seeds_reach_both_levels_of_every_setting(self):
        seen = {path: set() for path, _ in chooser.BACKGROUND}
        for seed in range(50):
            for path, value in chooser.background(seed).items():
                seen[path].add(value)
        self.assertEqual({path: len(values) for path, values in seen.items()},
                         {path: 2 for path, _ in chooser.BACKGROUND})  # fmt: skip

    def test_five_area_settings_none_of_them_a_vote_weight_or_count_setting(self):
        paths = [path for path, _ in chooser.BACKGROUND]
        self.assertEqual(len(set(paths)), 5)
        for path in paths:
            self.assertNotRegex(path, r"weight|counting|parent|tally_sheet|max_votes")
        for _, levels in chooser.BACKGROUND:
            for level in levels:
                self.assertNotIn("weight", level or "")

    def test_the_expected_tally_is_written_in_the_suite_and_never_derived_from_the_seed(self):
        text = SUITE.read_text()
        self.assertIn("Then the stored contest totals read Alice 4, Bob 3, Carol 2", text)
        self.assertIn("And the stored winner is Alice", text)
        self.assertIn("And the stored results of North alone read Alice 3, Bob 1, Carol 0", text)
        self.assertIn("And the stored results of South alone read Alice 1, Bob 2, Carol 2", text)
        expected_lines = [line for line in text.splitlines() if re.search(r"Alice \d", line)]
        self.assertTrue(all("${" not in line for line in expected_lines))

    def test_the_replay_command_names_the_seed_and_the_case(self):
        command = chooser.replay_command(4711)
        self.assertIn("--variable BACKGROUND_SEED:4711", command)
        self.assertIn(f"--test '{chooser.CASE}'", command)
        self.assertIn(chooser.CASE, SUITE.read_text())


if __name__ == "__main__":
    unittest.main()
