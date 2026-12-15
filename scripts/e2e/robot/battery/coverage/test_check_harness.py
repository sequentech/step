# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Rules of check_harness.py on a synthetic workflow and battery."""

import json
import tempfile
import unittest
from pathlib import Path

from scripts.e2e.robot.battery.coverage import check_harness

SUITE = """*** Test Cases ***
Core case
    [Tags]    lane-core
    No Operation

Stack case
    [Tags]    lane-stack
    No Operation
"""
# A workflow that derives its matrix and the aggregate's expected shards from the plan.
WORKFLOW = """jobs:
  plan:
    steps:
      - run: python3 scripts/e2e/selection.py --plan {plan} --github-output "$GITHUB_OUTPUT"
  battery:
    strategy:
      matrix:
        include: ${{{{ fromJSON(needs.plan.outputs.matrix) }}}}
{extra}
  coverage:
    env:
      ROBOT_SHARDS: ${{{{ needs.plan.outputs.shards }}}}
    steps:
      - run: coverage.py --strict
"""
PLURALITY = """*** Test Cases ***
Five ballots
    No Operation
"""


class ShardTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.base = root / "battery"
        (self.base / "fam").mkdir(parents=True)
        (self.base / "fam/fam.robot").write_text(SUITE)
        (self.base / "other").mkdir()
        (self.base / "other/other.robot").write_text(SUITE.replace("lane-stack", "lane-core").replace("Stack", "More"))
        self.plurality = root / "plurality.robot"
        self.plurality.write_text(PLURALITY)
        self.plan = root / "battery-shards.json"
        self.workflow = root / "robot-election.yml"
        self.shards = [{"shard": "core-fam", "lanes": "core", "paths": ["fam"]},
                       {"shard": "stack-fam", "lanes": "stack", "paths": ["fam"]},
                       {"shard": "core-other", "lanes": "core", "paths": ["other"]}]  # fmt: skip

    def problems(self, shards=None, workflow=None):
        self.plan.write_text(json.dumps({"shards": self.shards if shards is None else shards}))
        self.workflow.write_text(workflow if workflow is not None else WORKFLOW.format(plan=self.plan.name, extra=""))
        return check_harness.shard_problems(self.plan, self.workflow, self.base, self.plurality)

    def test_a_complete_plan_and_a_derived_workflow_pass(self):
        self.assertEqual(self.problems(), [])

    def test_each_case_in_exactly_one_shard(self):
        found = self.problems(self.shards[:2])
        self.assertTrue(any("'Core case'" in p and "0 shards" in p for p in found if "other.robot" in p))
        twice = self.problems(self.shards + [{"shard": "core-all", "lanes": "core", "paths": []}])
        self.assertTrue(any("runs in 2 shards" in p for p in twice))

    def test_a_shard_that_selects_no_case_fails(self):
        found = self.problems(self.shards + [{"shard": "browser-fam", "lanes": "browser", "paths": ["fam"]}])
        self.assertEqual(found, [f"{check_harness.relative(self.plan)}: shard browser-fam selects no case"])

    def test_the_plurality_shard_runs_the_plurality_story_with_its_electorate(self):
        plurality = {"shard": "plurality", "lanes": "plurality", "paths": [], "electorate": 1000}
        self.assertEqual(self.problems(self.shards + [plurality]), [])
        self.plurality.write_text("*** Test Cases ***\n")
        found = self.problems(self.shards + [plurality])
        self.assertEqual(found, [f"{check_harness.relative(self.plan)}: shard plurality selects no case"])

    def test_a_malformed_or_duplicate_shard_fails(self):
        for shards, wanted in (
            (self.shards + [dict(self.shards[0])], "core-fam is listed twice"),
            (self.shards + [{"shard": "x", "lanes": "core,nightly", "paths": []}], "unknown lane"),
            (self.shards + [{"shard": "x", "lanes": "core", "paths": ["absent"]}], "does not exist"),
            (self.shards + [{"shard": "x", "lanes": "core", "paths": "fam"}], "paths must be a list"),
        ):  # fmt: skip
            with self.subTest(wanted=wanted):
                self.assertTrue(any(wanted in p for p in self.problems(shards)), self.problems(shards))

    def test_a_workflow_matrix_that_is_not_the_plan_fails(self):
        static = WORKFLOW.format(plan=self.plan.name, extra="").replace(
            "include: ${{ fromJSON(needs.plan.outputs.matrix) }}",
            "include:\n          - shard: core-fam\n            lanes: core\n            paths: 'fam'")
        self.assertTrue(any("matrix" in p for p in self.problems(workflow=static)))
        listed = WORKFLOW.format(plan=self.plan.name, extra="").replace(
            "${{ needs.plan.outputs.shards }}", "core-fam=core stack-fam=stack")
        self.assertTrue(any("ROBOT_SHARDS" in p for p in self.problems(workflow=listed)))
        other = WORKFLOW.format(plan="other-plan.json", extra="")
        self.assertTrue(any("--plan" in p for p in self.problems(workflow=other)))

    def test_a_missing_plan_or_workflow_is_a_problem_not_a_crash(self):
        missing = self.workflow.parent / "absent.yml"
        self.assertEqual(check_harness.preflight_problems(missing), [f"{missing}: no such workflow"])
        self.workflow.write_text(WORKFLOW.format(plan=self.plan.name, extra=""))
        self.assertEqual(check_harness.shard_problems(missing, self.workflow, self.base, self.plurality),
                         [f"{missing}: no such shard plan"])  # fmt: skip
        self.plan.write_text(json.dumps({"shards": self.shards}))
        self.assertEqual(check_harness.shard_problems(self.plan, missing, self.base, self.plurality),
                         [f"{missing}: no such workflow"])  # fmt: skip

    def test_each_product_selection_is_partitioned_on_its_own(self):
        # A case only one product runs still lands in one shard of that product's selection, and a
        # shard whose only cases belong to the other product selects nothing for this one.
        (self.base / "fam/fam.robot").write_text(SUITE.replace("lane-stack", "lane-stack    product:ovcs"))
        found = self.problems()
        self.assertEqual(found, [f"release-10.1 selection: {check_harness.relative(self.plan)}: "
                                 "shard stack-fam selects no case"])  # fmt: skip
        both = self.shards + [{"shard": "stack-all", "lanes": "stack", "paths": []}]
        found = self.problems(both)
        self.assertTrue(any(p.startswith("ovcs selection: ") and "runs in 2 shards" in p for p in found), found)

    def test_the_real_plan_and_workflow_agree(self):
        self.assertEqual(check_harness.shard_problems(), [])


class ProductTagTests(unittest.TestCase):
    CASE = """*** Test Cases ***
Tagged case
    [Tags]    lane-core    layer:core-library    {tags}
    No Operation
"""

    def problems(self, tags):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        base = Path(directory.name)
        (base / "fam").mkdir()
        (base / "fam/fam.robot").write_text(self.CASE.format(tags=tags))
        lanes, layers = check_harness.lane_problems(base)
        return lanes + layers

    def test_no_tag_or_one_known_product_tag_passes(self):
        for tags in ("", "product:ovcs", "product:release-10.1"):
            with self.subTest(tags=tags):
                self.assertEqual(self.problems(tags), [])

    def test_two_or_unknown_product_tags_fail(self):
        for tags in ("product:ovcs    product:release-10.1", "product:10.1"):
            with self.subTest(tags=tags):
                found = self.problems(tags)
                self.assertTrue(any("product tag" in p for p in found), found)

    def test_the_product_file_names_a_known_product(self):
        import os
        from unittest import mock

        with mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "release-10.1"}):
            self.assertEqual(check_harness.product_problems(), [])
        with mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "10.1"}):
            self.assertTrue(check_harness.product_problems())


class BashTests(unittest.TestCase):
    def test_every_runner_script_is_checked(self):
        # Each product branch has its own runner scripts; every one of them is checked.
        names = {path.name for path in check_harness.SCRIPTS}
        self.assertLessEqual({"run.sh", "build.sh", "free_space.sh"}, names)
        self.assertEqual({path.name for path in check_harness.HARNESS.glob("*.sh")}, names)


if __name__ == "__main__":
    unittest.main()
