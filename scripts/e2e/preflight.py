# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Run every harness unit-test module under scripts/e2e in one process.

Modules are found by name (test_*.py), so a new module beside a battery library is collected
without touching the workflow. The harness tools are step-robot subcommands, tested by
`cargo test -p step-robot`; this runs the Python keyword libraries' and runners' unit tests while
they remain. A module that collects no test fails the run. Without Robot
Framework on the path, a module that needs it is reported as skipped, unless
STEP_E2E_REQUIRE_ROBOT is set, as in CI, where its absence fails the run.

    PYTHONPATH=<robotframework wheel> python3 -m scripts.e2e.preflight
"""

import importlib
import os
import sys
import unittest
from pathlib import Path

HARNESS = Path(__file__).resolve().parent
ROOT = HARNESS.parents[1]
# test_journeys is the live integration suite. run.sh starts its services and supplies
# its environment inside the driver. Preflight must also work before Docker starts.
OWN_DISCOVERY = (HARNESS / "robot/planning", HARNESS / "journeys/test_journeys.py")


def modules(base=HARNESS):
    found = []
    for path in sorted(base.rglob("test_*.py")):
        if "__pycache__" in path.parts or any(path.is_relative_to(own) for own in OWN_DISCOVERY):
            continue
        found.append(".".join(path.relative_to(ROOT).with_suffix("").parts))
    return found


def needs_missing_robot(name):
    """Whether importing a module fails only because Robot Framework is not installed."""
    try:
        importlib.import_module(name)
    except ModuleNotFoundError as error:
        return (error.name or "").split(".")[0] == "robot"
    return False


def main():
    suite, empty, skipped = unittest.TestSuite(), [], []
    for name in modules():
        if not os.environ.get("STEP_E2E_REQUIRE_ROBOT") and needs_missing_robot(name):
            skipped.append(name)
            continue
        tests = unittest.defaultTestLoader.loadTestsFromName(name)
        if not tests.countTestCases():
            empty.append(name)
        suite.addTests(tests)
    for name in skipped:
        print(f"{name}: skipped, needs Robot Framework on PYTHONPATH", file=sys.stderr)
    print(f"Collected {suite.countTestCases()} tests from {len(modules()) - len(skipped)} modules", file=sys.stderr)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    for name in empty:
        print(f"{name}: no test collected", file=sys.stderr)
    return 0 if result.wasSuccessful() and not empty else 1


if __name__ == "__main__":
    sys.exit(main())
