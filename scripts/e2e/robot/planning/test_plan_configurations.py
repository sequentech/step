# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""Check the coverage promise and the high-risk hand-written planning examples."""

import itertools
import json
import unittest

from plan_configurations import MODEL, build_candidates, select_rows
from readable_stories import STORIES, describe


class ElectionPlanTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.model = json.loads(MODEL.read_text())

    def test_every_feasible_pair_level_and_named_case_is_planned(self):
        for branch in self.model["source_revisions"]:
            for battery in self.model["batteries"]:
                if branch not in battery.get("branches", [branch]):
                    continue
                with self.subTest(branch=branch, battery=battery["id"]):
                    domains = dict(battery["factors"])
                    domains.update(battery.get("branch_factors", {}).get(branch, {}))
                    rules = battery.get("exclude", []) + battery.get(
                        "branch_exclude", {}
                    ).get(branch, [])
                    feasible = []
                    for values in itertools.product(*domains.values()):
                        scenario = dict(zip(domains, values))
                        if any(rule.items() <= scenario.items() for rule in rules):
                            continue
                        feasible.append(scenario)
                    candidates, pair_count, named_count = build_candidates(
                        battery, branch
                    )
                    selected = [row for row, _, _ in select_rows(candidates)]
                    self.assertEqual(feasible, [row for row, _, _ in candidates])
                    pairs = lambda rows: {
                        pair
                        for row in rows
                        for pair in itertools.combinations(sorted(row.items()), 2)
                    }
                    levels = lambda rows: {item for row in rows for item in row.items()}
                    self.assertEqual(pairs(feasible), pairs(selected))
                    self.assertEqual(levels(feasible), levels(selected))
                    self.assertEqual(pair_count, len(pairs(feasible)))
                    named = [
                        item
                        for item in battery.get("must", [])
                        if branch in item.get("branches", [branch])
                    ]
                    self.assertEqual(named_count, len(named))
                    for item in named:
                        self.assertTrue(
                            any(
                                item["when"].items() <= row.items() for row in selected
                            ),
                            item,
                        )
                    for row in feasible:
                        story = describe(battery["id"], row)
                        self.assertEqual(set(story), {"title", "given", "when", "then"})
                        self.assertTrue(all(value.strip() for value in story.values()))

    def test_supported_system_and_named_refusal_are_distinct(self):
        batteries = {b["id"]: b for b in self.model["batteries"]}
        self.assertEqual(set(batteries), set(STORIES))
        for branch in self.model["source_revisions"]:
            system, _, _ = build_candidates(batteries["system"], branch)
            self.assertFalse(
                any(
                    row["algorithm"] == "instant-runoff"
                    and row["contest_encryption"] == "multiple-contests"
                    for row, _, _ in system
                )
            )
        story = describe(
            "codec-guards",
            {
                "contest_mix": "plurality-and-irv",
                "encoding": "multiple-contests",
                "consumer": "browser-wasm",
            },
        )
        self.assertIn("No cast ballot", story["then"])

    def test_full_tie_and_partial_tie_have_different_observations(self):
        base = {
            "duplicates": "allowed-warn-and-dialog",
            "gaps": "allowed-warn-and-dialog",
            "tie_breaking": "external-procedure",
        }
        partial = describe("ranks", {**base, "ballots": "partial-elimination-tie"})[
            "then"
        ]
        full = describe("ranks", {**base, "ballots": "full-tie"})["then"]
        self.assertIn("both leave", partial)
        self.assertIn("waits for an external winner decision", full)

    def test_individual_weights_distinguish_people_from_weighted_marks(self):
        story = describe(
            "weights",
            {
                "weighted_voting": "voters-weighted-voting",
                "geography": "two-child-areas",
                "turnout": "one-abstention",
                "tally": "repeat",
            },
        )
        self.assertIn("A receives 5, B receives 15", story["then"])
        self.assertIn("10 distinct voters", story["then"])

    def test_combined_weighted_fixtures_count_people_and_paper_separately(self):
        base = {
            "contest_encryption": "single-contest",
            "geography": "parent-and-two-children",
            "weight": "area-weighted",
            "browser_client": "online",
            "ceremony": "automatic",
        }
        ranked = describe(
            "system", {**base, "algorithm": "instant-runoff", "paper_sheet": "none"}
        )
        self.assertIn("C wins six to four", ranked["then"])
        sheets = describe(
            "system",
            {**base, "algorithm": "plurality-at-large", "paper_sheet": "approved"},
        )
        self.assertIn("parent receives A10/B7", sheets["then"])

    def test_revote_fixture_has_an_independent_count(self):
        outcomes = {"omitted": ("A", 1), "0": ("C", 3), "1": ("A", 1), "2": ("B", 2)}
        for limit, (winner, receipts) in outcomes.items():
            story = describe(
                "revotes",
                {
                    "num_allowed_revotes": limit,
                    "attempts": "A-then-B-then-C",
                    "between_attempts": "unchanged",
                },
            )
            self.assertIn(f"Only {winner} receives", story["then"])
            self.assertIn(f"{receipts} accepted receipt", story["then"])


if __name__ == "__main__":
    unittest.main()
