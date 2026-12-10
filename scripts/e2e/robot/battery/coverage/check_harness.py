# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Supplementary harness checks that need no stack.

- Test-support Rust tools are cargo examples of release crates, built with the
  release lock and vendored sources: no Cargo.lock or [workspace] manifest may
  live under scripts/e2e.
- Every battery case carries exactly one lane tag.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[5]
HARNESS = ROOT / "scripts/e2e"
BATTERY = HARNESS / "robot/battery"
LANES = {"lane-core", "lane-stack", "lane-browser"}


def stray_workspaces(base=HARNESS):
    problems = [f"{path}: own lock file" for path in base.rglob("Cargo.lock")]
    for manifest in base.rglob("Cargo.toml"):
        if re.search(r"^\s*\[workspace\]", manifest.read_text(), re.MULTILINE):
            problems.append(f"{manifest}: own [workspace]")
        else:
            problems.append(f"{manifest}: standalone crate; use a release crate example")
    return problems


def lane_problems(base=BATTERY):
    from robot.api import TestSuite

    if not base.is_dir() or not any(base.rglob("*.robot")):
        return []
    suite = TestSuite.from_file_system(str(base))
    problems = []

    def visit(suite):
        for test in suite.tests:
            lanes = LANES.intersection(str(tag) for tag in test.tags)
            if len(lanes) != 1:
                problems.append(f"{suite.source}: {test.name!r} has lane tags {sorted(lanes)}")
        for child in suite.suites:
            visit(child)

    visit(suite)
    return problems


def main():
    problems = stray_workspaces() + lane_problems()
    for problem in problems:
        print(problem, file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
