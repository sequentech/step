# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Run every harness unit-test module under scripts/e2e in one process.

Modules are found by name (test_*.py), so a new module beside a battery library is collected
without touching the workflow. The planning directory imports its siblings by bare name and keeps
its own `unittest discover` step. A module that collects no test fails the run.

    PYTHONPATH=<robotframework wheel> python3 -m scripts.e2e.preflight
"""

import sys
import unittest
from pathlib import Path

HARNESS = Path(__file__).resolve().parent
ROOT = HARNESS.parents[1]
OWN_DISCOVERY = (HARNESS / "robot/planning",)


def modules(base=HARNESS):
    found = []
    for path in sorted(base.rglob("test_*.py")):
        if "__pycache__" in path.parts or any(path.is_relative_to(own) for own in OWN_DISCOVERY):
            continue
        found.append(".".join(path.relative_to(ROOT).with_suffix("").parts))
    return found


def main():
    suite, empty = unittest.TestSuite(), []
    for name in modules():
        tests = unittest.defaultTestLoader.loadTestsFromName(name)
        if not tests.countTestCases():
            empty.append(name)
        suite.addTests(tests)
    print(f"Collected {suite.countTestCases()} tests from {len(modules())} modules", file=sys.stderr)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    for name in empty:
        print(f"{name}: no test collected", file=sys.stderr)
    return 0 if result.wasSuccessful() and not empty else 1


if __name__ == "__main__":
    sys.exit(main())
