# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""Backend E2E driver, run inside the compose network by scripts/e2e/run.sh.

python3 -m scripts.e2e.journeys bootstrap
python3 -m scripts.e2e.journeys test [-k PATTERN]
python3 -m scripts.e2e.journeys sealed
"""

import argparse
import json
import sys
import time
import unittest

from . import bootstrap, test_journeys
from .client import OUTPUT


class JourneyResult(unittest.TextTestResult):
    """Record every outcome with its elapsed time."""

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.records = []

    def startTest(self, test):
        self._started = time.monotonic()
        super().startTest(test)

    def _record(self, test, outcome, detail=""):
        self.records.append(
            {
                "test": getattr(test, "_testMethodName", str(test)),
                "outcome": outcome,
                "seconds": round(
                    time.monotonic() - getattr(self, "_started", time.monotonic()), 1
                ),
                "detail": detail.strip(),
            }
        )

    def addSuccess(self, test):
        super().addSuccess(test)
        self._record(test, "pass")

    def addFailure(self, test, err):
        super().addFailure(test, err)
        self._record(test, "fail", str(err[1]))

    def addExpectedFailure(self, test, err):
        super().addExpectedFailure(test, err)
        self._record(test, "expected failure", str(err[1]))

    def addUnexpectedSuccess(self, test):
        super().addUnexpectedSuccess(test)
        self._record(test, "unexpected success")

    def addError(self, test, err):
        super().addError(test, err)
        self._record(test, "error", f"{err[0].__name__}: {err[1]}")

    def addSkip(self, test, reason):
        super().addSkip(test, reason)
        self._record(test, "skip", reason)


def run_tests(pattern):
    loader = unittest.TestLoader()
    tests = list(loader.loadTestsFromTestCase(test_journeys.BackendJourneys))
    if not tests:
        print("No backend journeys were discovered", file=sys.stderr)
        return 2
    if pattern:
        matching = [
            index for index, test in enumerate(tests) if pattern in test._testMethodName
        ]
        if not matching:
            print(f"No journey matches {pattern!r}", file=sys.stderr)
            return 2
        tests = tests[: matching[-1] + 1]
    return run_suite(tests)


def run_sealed():
    """The sealed trustee keys journey, after the bootstrap journey it needs."""
    return run_suite(
        [
            test_journeys.BackendJourneys("test_1_super_tenant_bootstrap"),
            test_journeys.BackendJourneys("journey_sealed_trustee_keys"),
        ]
    )


def run_suite(tests):
    suite = unittest.TestSuite(tests)
    runner = unittest.TextTestRunner(
        stream=sys.stdout, verbosity=2, resultclass=JourneyResult
    )
    result = runner.run(suite)
    (OUTPUT / "journeys.json").write_text(json.dumps(result.records, indent=2))
    width = max((len(r["test"]) for r in result.records), default=0)
    print("\nJourney results:")
    for record in result.records:
        summary = record["detail"].splitlines()[0][:120] if record["detail"] else ""
        print(
            f"  {record['test']:<{width}}  {record['outcome']:<18} {record['seconds']:>6.1f}s  {summary}"
        )
    return (
        0
        if result.wasSuccessful() and not (result.skipped or result.expectedFailures)
        else 1
    )


def main():
    parser = argparse.ArgumentParser(
        prog="python3 -m scripts.e2e.journeys", description=__doc__
    )
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser(
        "bootstrap",
        help="Wait for the super tenant and prepare the administrator and trustees",
    )
    test = commands.add_parser("test", help="Run the journeys in order")
    test.add_argument(
        "-k",
        dest="pattern",
        help="Run through the last matching journey, including prerequisites",
    )
    commands.add_parser(
        "sealed",
        help="Run the sealed trustee keys journey (needs the sealed overlay)",
    )
    arguments = parser.parse_args()
    OUTPUT.mkdir(parents=True, exist_ok=True)
    if arguments.command == "bootstrap":
        return bootstrap.main()
    if arguments.command == "sealed":
        return run_sealed()
    return run_tests(arguments.pattern)


if __name__ == "__main__":
    sys.exit(main())
