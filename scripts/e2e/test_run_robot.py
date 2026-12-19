# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""scripts/e2e/run.sh --suite robot with a fake Docker and step-robot: no daemon, no stack.

Every selected lane must run, and a run whose lanes select no case must fail: a replay of one
browser case must never end in success having run nothing. The harness tools the fake does not
stand in for (product, seed, image plan, retry, selection) are a built step-robot's:
STEP_E2E_STEP_ROBOT, else packages/target/debug/step-robot; without one the tests skip, and fail
when STEP_E2E_REQUIRE_TOOLS=1 (set by the robot-election workflow, which builds every tool),
where a skip would hide that they never ran. CI=true alone decides nothing.
"""

import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PORTAL_OVERLAY = ".devcontainer/docker-compose-robot-portal.yml"

# Docker: logs each call; Compose's configuration names the stack's services (and the portals'
# when the portal overlay is given); a lane writes an output.xml with FAKE_LANE_SELECTED cases
# (default 1), or none at all with FAKE_DOCKER_MODE=no-output.
FAKE_DOCKER = r"""#!/usr/bin/env python3
import json, os, sys, time
from pathlib import Path
args = sys.argv[1:]
with open(os.environ["FAKE_DOCKER_LOG"], "a") as log:
    log.write(json.dumps(args) + "\n")
mode = os.environ.get("FAKE_DOCKER_MODE", "success")
if args[0] == "info":
    print(os.environ["FAKE_DOCKER_ROOT"])
    sys.exit(0)
if args[0] == "kill" and mode == "overrun":
    # The watchdog's SIGINT reaches the lane's runner, which stops after its running case.
    Path(os.environ["FAKE_DOCKER_ROOT"], "interrupted").write_text(" ".join(args))
if args[0] == "kill" and mode == "ended":
    # The lane's container is already gone: the interrupt reaches nothing.
    sys.exit(1)
if args[0] != "compose":
    sys.exit(0)
portal = any("robot-portal" in arg for arg in args)
names = os.environ["FAKE_SERVICES"].split() + ["driver"]
if portal:
    names += ["voting-portal", "admin-portal", "portal-browser"]
if "config" in args and "--services" in args:
    print("\n".join(names))
elif "config" in args and "json" in args:
    services = {name: {"image": "runtime:local"} for name in names}
    services["harvest"]["build"] = {"context": "."}
    services["keycloak"] = {"image": "keycloak:pinned"}
    print(json.dumps({"services": services}))
elif "ps" in args and mode == "sampled" and "--quiet" in args:
    # The stack's running containers: harvest has none.
    if args[-1] != "harvest":
        print("id-" + args[-1])
elif "ps" in args and mode == "sampled" and "{{.Service}} {{.ID}}" in args:
    for service in ("windmill", "graphql-engine", "beat"):
        print(service, "id-" + service)
elif "run" in args and "--outputdir" in args:
    lane = args[args.index("--outputdir") + 1].rsplit("/", 1)[1]
    if mode == "ended":
        # A lane that ends just after its budget: the watchdog's interrupt finds no container.
        time.sleep(3)
    if mode == "overrun":
        # A lane that runs until the watchdog interrupts it, then passes every case it ran.
        import time
        interrupted = Path(os.environ["FAKE_DOCKER_ROOT"], "interrupted")
        Path(os.environ["FAKE_DOCKER_ROOT"], "lane-started").write_text(str(os.getpid()))
        deadline = time.monotonic() + 25
        while not interrupted.exists() and time.monotonic() < deadline:
            time.sleep(0.05)
    if mode != "no-output":
        output = Path(os.environ["STEP_E2E_OUTPUT_DIR"], "robot", lane, "output.xml")
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text('<robot><statistics><total><stat pass="%s" fail="0" skip="0">All Tests'
                          '</stat></total></statistics></robot>' % os.environ.get("FAKE_LANE_SELECTED", "1"))
"""

# The host's step-robot: a dry run writes Robot's statistics with FAKE_SELECTED cases (default 1),
# FAKE_EMPTY_LANE's none (its --name), where it is asked to; the checks and reports only log;
# every other tool is the real one.
FAKE_STEP_ROBOT = r"""#!/bin/sh
echo "$*" >> "$FAKE_STEP_ROBOT_LOG"
case "$1" in
    --dryrun)
        output=
        previous=
        selected=${FAKE_SELECTED:-1}
        for arg in "$@"; do
            if [ "$previous" = --output ]; then output=$arg; fi
            if [ "$previous" = --name ] && [ "$arg" = "${FAKE_EMPTY_LANE:-}" ]; then selected=0; fi
            previous=$arg
        done
        if [ -n "$output" ] && [ "$output" != NONE ]; then
            printf '<robot><statistics><total><stat pass="%s" fail="0" skip="0">All Tests</stat></total></statistics></robot>' \
                "$selected" > "$output"
        fi
        exit 0 ;;
    check-harness|coverage|scan-artifacts|--version) exit 0 ;;
esac
exec "$FAKE_REAL_STEP_ROBOT" "$@"
"""


def real_step_robot():
    """The built step-robot the fake delegates the real tools to, or None."""
    for candidate in (os.environ.get("STEP_E2E_STEP_ROBOT"), ROOT / "packages/target/debug/step-robot"):
        if candidate and Path(candidate).is_file() and os.access(candidate, os.X_OK):
            return str(candidate)
    return None


def lacking(case, what):
    """Skips `case` for want of `what`, or fails it when STEP_E2E_REQUIRE_TOOLS=1.

    The robot-election workflow sets it in the steps that build every tool these tests need:
    a skip there would hide that they never ran. Other workflows that run these tests without
    a step-robot (journeys, the tooling suites) leave it unset and skip.
    """
    if os.environ.get("STEP_E2E_REQUIRE_TOOLS") == "1":
        case.fail(f"needs {what}, which STEP_E2E_REQUIRE_TOOLS=1 requires")
    case.skipTest(f"needs {what}")


class RobotRun(unittest.TestCase):
    def setUp(self):
        real = real_step_robot()
        if real is None:
            lacking(self, "a built step-robot: STEP_E2E_STEP_ROBOT or packages/target/debug/step-robot")
        temporary = tempfile.TemporaryDirectory(prefix="step-e2e-robot-run-test-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        e2e = self.root / "scripts/e2e"
        e2e.mkdir(parents=True)
        for name in ("run.sh", "free_space.sh", "project_lock.py", "product"):
            shutil.copyfile(ROOT / "scripts/e2e" / name, e2e / name)
        for name in ("run.sh", "free_space.sh"):
            (e2e / name).chmod(0o755)
        battery = e2e / "robot/battery"
        for family in ("ballot", "portal"):
            (battery / family).mkdir(parents=True)
            (battery / family / "cases.robot").write_text("*** Test Cases ***\n")
        (e2e / "robot/plurality.robot").write_text("*** Test Cases ***\n")
        devcontainer = self.root / ".devcontainer"
        devcontainer.mkdir()
        (devcontainer / ".env.development").write_text("# synthetic test environment\n")
        for name in ("docker-compose.yml", "docker-compose-robot.yml", "docker-compose-robot-portal.yml",
                     "docker-compose-robot-benchmark.yml"):  # fmt: skip
            (devcontainer / name).write_text("services: {}\n")
        fakebin = self.root / "fakebin"
        fakebin.mkdir()
        (fakebin / "docker").write_text(FAKE_DOCKER)
        (fakebin / "docker").chmod(0o755)
        step_robot = self.root / "fake-step-robot"
        step_robot.write_text(FAKE_STEP_ROBOT)
        step_robot.chmod(0o755)
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        for name in ("harvest", "windmill", "beat", "step-cli", "server", "bb_helper", "trustee",
                     "gen_trustee_config", "step-robot"):  # fmt: skip
            (bin_dir / name).write_text("#!/bin/sh\n")
            (bin_dir / name).chmod(0o755)
        script = (ROOT / "scripts/e2e/run.sh").read_text()
        services = script[script.index("\nservices=(") + len("\nservices=("):]
        services = services[: services.index(")")].split()
        self.log = self.root / "docker.jsonl"
        self.tool_log = self.root / "step-robot.log"
        self.env = {key: value for key, value in os.environ.items()
                    if not key.startswith(("STEP_E2E_", "STEP_ROBOT_", "GITHUB_"))}  # fmt: skip
        self.env.update(
            PATH=f"{fakebin}:{os.environ['PATH']}",
            FAKE_DOCKER_LOG=str(self.log),
            FAKE_DOCKER_ROOT=str(self.root),
            FAKE_SERVICES=" ".join(services),
            FAKE_STEP_ROBOT_LOG=str(self.tool_log),
            FAKE_REAL_STEP_ROBOT=real,
            STEP_E2E_STEP_ROBOT=str(step_robot),
            STEP_E2E_BIN_DIR=str(bin_dir),
            STEP_E2E_IMAGE_TAG="test",
            STEP_E2E_MIN_FREE_GB="0",
            STEP_E2E_WARN_FREE_GB="0",
        )

    def run_sh(self, *args, **environment):
        project = environment.pop("STEP_E2E_PROJECT", "robot-run-test-%d" % os.getpid())
        return subprocess.run([str(self.root / "scripts/e2e/run.sh"), "--suite", "robot", *args],
                              env={**self.env, "STEP_E2E_PROJECT": project, **environment},
                              cwd=self.root, capture_output=True, text=True, timeout=120, check=False)  # fmt: skip

    def calls(self):
        if not self.log.exists():
            return []
        return [json.loads(line) for line in self.log.read_text().splitlines()]

    def lanes_run(self):
        return [call[call.index("--outputdir") + 1].rsplit("/", 1)[1]
                for call in self.calls() if call[0] == "compose" and "--outputdir" in call]  # fmt: skip

    def test_a_browser_replay_without_an_overlay_runs_the_browser_lane_with_the_portals(self):
        # The Explorer's replay of a browser case names no overlay: the lane must still run.
        result = self.run_sh("--lanes", "browser", "--test", "A browser case", "--skip-build", "--skip-images")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("skipped", result.stdout + result.stderr)
        self.assertEqual(self.lanes_run(), ["browser"])
        (lane,) = [call for call in self.calls() if "--outputdir" in call]
        self.assertIn(PORTAL_OVERLAY, lane)
        self.assertIn("A browser case", lane)
        (up,) = [call for call in self.calls() if call[0] == "compose" and "up" in call and "--wait" in call]
        self.assertIn(PORTAL_OVERLAY, up)
        for portal in ("voting-portal", "admin-portal", "portal-browser"):
            self.assertIn(portal, up)

    def test_an_operator_overlay_is_kept_for_the_browser_lane(self):
        overlay = self.root / "mine.yml"
        overlay.write_text("services: {}\n")
        result = self.run_sh("--lanes", "browser", "--skip-build", "--skip-images",
                             STEP_E2E_COMPOSE_OVERLAY=str(overlay))  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        (lane,) = [call for call in self.calls() if "--outputdir" in call]
        self.assertIn(str(overlay), lane)

    def test_a_selection_of_no_case_fails_even_unfiltered(self):
        result = self.run_sh("--lanes", "browser", "--test", "No such case", "--skip-build", "--skip-images",
                             FAKE_LANE_SELECTED="0")  # fmt: skip
        self.assertEqual(result.returncode, 1)
        self.assertIn("Failed: empty-selection", result.stderr)
        self.assertIn("selected no case", result.stderr)
        result = self.run_sh("--lanes", "core", "--paths", "ballot", "--skip-build", "--skip-images",
                             FAKE_LANE_SELECTED="0")  # fmt: skip
        self.assertEqual(result.returncode, 1)
        self.assertIn("--lanes core --paths ballot selected no case", result.stderr)

    def test_a_lane_the_watchdog_interrupts_fails_even_when_its_cases_passed(self):
        # Review round 5: past its budget a lane was interrupted, and its cases' outcome alone
        # decided the run: a lane stopped after a passing case passed.
        project = "robot-run-overrun-%d" % os.getpid()
        result = self.run_sh("--lanes", "core", "--skip-build", "--skip-images", STEP_E2E_PROJECT=project,
                             FAKE_DOCKER_MODE="overrun", STEP_E2E_LANE_SECONDS="1")  # fmt: skip
        self.assertEqual((self.root / "interrupted").read_text(), f"kill --signal INT {project}-robot-core")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("Lane core used its budget of 1 seconds", result.stderr)
        self.assertIn("Lane core ran past its budget: it fails", result.stderr)
        self.assertIn("Failed: core", result.stderr)
        self.assertEqual(list(self.root.rglob(".lane-overran-*")), [])
        # Within its budget the same lane passes.
        (self.root / "interrupted").write_text("")
        result = self.run_sh("--lanes", "core", "--skip-build", "--skip-images", STEP_E2E_PROJECT=project,
                             FAKE_DOCKER_MODE="overrun", STEP_E2E_LANE_SECONDS="60")  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("Failed", result.stderr)
        # Review round 6: the mark was written before the interrupt, so a lane that ended as
        # its budget ran out failed though nothing interrupted it.
        result = self.run_sh("--lanes", "core", "--skip-build", "--skip-images", STEP_E2E_PROJECT=project,
                             FAKE_DOCKER_MODE="ended", STEP_E2E_LANE_SECONDS="1")  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Lane core used its budget of 1 seconds", result.stderr)
        self.assertNotIn("ran past its budget", result.stderr)
        self.assertEqual(list(self.root.rglob(".lane-overran-*")), [])

    def test_a_run_interrupted_mid_lane_leaves_no_watchdog_behind(self):
        # Review round 4: a run interrupted mid-lane left the watchdog to kill a container
        # later; finish stops it. The lane's budget passes after the run has ended.
        run = subprocess.Popen([str(self.root / "scripts/e2e/run.sh"), "--suite", "robot", "--lanes", "core",
                                "--skip-build", "--skip-images"], cwd=self.root,
                               env={**self.env, "STEP_E2E_PROJECT": "robot-run-stopped-%d" % os.getpid(),
                                    "FAKE_DOCKER_MODE": "overrun", "STEP_E2E_LANE_SECONDS": "8"},
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)  # fmt: skip
        started = self.root / "lane-started"
        try:
            deadline = time.monotonic() + 60
            while not started.exists() and time.monotonic() < deadline:
                time.sleep(0.05)
            self.assertTrue(started.exists(), "the lane never started")
            time.sleep(0.2)
            # The run is stopped, and its lane's runner dies with it: the watchdog is left.
            run.terminate()
            os.kill(int(started.read_text()), signal.SIGKILL)
            run.communicate(timeout=30)
        finally:
            if run.poll() is None:
                run.kill()
                run.communicate()
        self.assertEqual(run.returncode, 143)
        # Past the budget, a watchdog still alive would have sent the lane its SIGINT.
        time.sleep(10)
        self.assertFalse((self.root / "interrupted").exists())
        self.assertEqual([call for call in self.calls() if call[0] == "kill"], [])

    def test_a_lane_that_writes_no_output_fails(self):
        result = self.run_sh("--lanes", "core", "--skip-build", "--skip-images", FAKE_DOCKER_MODE="no-output")
        self.assertEqual(result.returncode, 1)
        self.assertIn("Failed: core", result.stderr)

    def test_the_dry_run_fails_a_selection_of_no_case(self):
        result = self.run_sh("--dry-run-only", "--lanes", "browser", "--test", "No such case", FAKE_SELECTED="0",
                             STEP_E2E_OUTPUT_DIR=str(self.root / "dry"))  # fmt: skip
        self.assertEqual(result.returncode, 1)
        self.assertIn("--lanes browser --test 'No such case' selected no case", result.stderr)
        self.assertEqual(self.calls(), [])
        result = self.run_sh("--dry-run-only", "--lanes", "browser", "--test", "A case",
                             STEP_E2E_OUTPUT_DIR=str(self.root / "dry"))  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_each_lane_named_must_select_a_case(self):
        # Review round 4: a lane that selected nothing passed when another lane selected a case.
        result = self.run_sh("--dry-run-only", "--lanes", "core,stack", "--paths", "ballot",
                             FAKE_EMPTY_LANE="Stack lane", STEP_E2E_OUTPUT_DIR=str(self.root / "dry"))  # fmt: skip
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("selected no case in the stack lane", result.stderr)
        # Without --lanes, a filter may select its cases in any of the lanes.
        result = self.run_sh("--dry-run-only", "--paths", "ballot", FAKE_EMPTY_LANE="Stack lane",
                             STEP_E2E_OUTPUT_DIR=str(self.root / "dry"))  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_lane_list_of_only_commas_runs_nothing_and_fails(self):
        for lanes in (",", ",,"):
            result = self.run_sh("--dry-run-only", "--lanes", lanes, STEP_E2E_OUTPUT_DIR=str(self.root / "dry"))
            self.assertEqual(result.returncode, 2, lanes)
            self.assertIn("names no lane", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_a_lane_list_with_spaces_is_refused_rather_than_dropping_a_lane(self):
        # Review round 5: "core, stack" ran core alone, since " stack" matched no lane.
        # Review round 6: read stopped at a newline, so "core<newline>stack" ran core alone.
        for lanes in ("core, stack", " core", "core ,stack", " , ", "core,stack ", "core\nstack", "Core"):
            result = self.run_sh("--dry-run-only", "--lanes", lanes, STEP_E2E_OUTPUT_DIR=str(self.root / "dry"))
            self.assertEqual(result.returncode, 2, (lanes, result.stderr))
            self.assertIn("without spaces", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_the_plurality_lane_gets_its_electorate_for_the_explorer(self):
        result = self.run_sh("--lanes", "plurality", "--skip-build", "--skip-images", STEP_ROBOT_ELECTORATE="1000")
        self.assertEqual(result.returncode, 0, result.stderr)
        (lane,) = [call for call in self.calls() if "--outputdir" in call]
        self.assertIn("STEP_ROBOT_ELECTORATE=1000", lane)
        self.assertIn("ELECTORATE:1000", lane)

    # Review round 6: the sampler covers every container of the stack, names a required service
    # that has none, and an OOM kill it counted fails the run even after the last case.
    def test_the_plurality_lane_samples_the_whole_stack_and_fails_on_its_oom_kills(self):
        sampler = self.root / "scripts/e2e/sample-memory.sh"
        sampler.write_text('#!/bin/sh\necho "$@" > "$FAKE_DOCKER_ROOT/sampler-args"\n'
                           'mkdir -p "$(dirname "$1")"\nprintf "%b" "$FAKE_SAMPLES" > "$1"\n')
        sampler.chmod(0o755)
        samples = "#\tinterval\t1\n1000\twindmill\t100\t200\t0\t5\n1000\tbeat\tcpu\t7\n"
        for kills, code in (("0", 0), ("1", 1)):
            with self.subTest(kills=kills):
                output = self.root / ("out-" + kills)
                result = self.run_sh("--lanes", "plurality", "--skip-build", "--skip-images",
                                     STEP_E2E_OUTPUT_DIR=str(output), FAKE_DOCKER_MODE="sampled",
                                     FAKE_SAMPLES=samples + f"2000\twindmill\t100\t200\t{kills}\t9\n")  # fmt: skip
                self.assertEqual(result.returncode, code, result.stderr)
                arguments = (self.root / "sampler-args").read_text().split()
                self.assertEqual(arguments[0], str(output / "benchmarks/memory.tsv"))
                self.assertIn("harvest=", arguments)
                self.assertIn("immudb=id-immudb", arguments)
                others = arguments[arguments.index("--") + 1:]
                self.assertEqual(others, ["graphql-engine=id-graphql-engine", "beat=id-beat"])
                if code:
                    self.assertIn("for lack of memory since their containers started: windmill", result.stderr)
                    self.assertIn("plurality-oom", result.stderr)

    def test_the_explorer_records_the_commit_it_is_given(self):
        commit = "0123456789abcdef0123456789abcdef01234567"
        result = self.run_sh("--lanes", "core", "--skip-build", "--skip-images", STEP_E2E_COMMIT=commit)
        self.assertEqual(result.returncode, 0, result.stderr)
        (lane,) = [call for call in self.calls() if "--outputdir" in call]
        self.assertIn("STEP_E2E_COMMIT=" + commit, lane)


class MissingTools(unittest.TestCase):
    """Review round 5: without a built step-robot these tests skipped, under CI too."""

    def test_a_missing_step_robot_skips_locally_and_fails_under_ci(self):
        from unittest.mock import patch

        case = RobotRun("test_a_lane_list_of_only_commas_runs_nothing_and_fails")
        with patch(f"{__name__}.real_step_robot", return_value=None):
            with patch.dict(os.environ, {"STEP_E2E_REQUIRE_TOOLS": "1"}):
                try:
                    case.setUp()
                except unittest.SkipTest as skipped:
                    self.fail(f"skipped though STEP_E2E_REQUIRE_TOOLS=1: {skipped}")
                except case.failureException as failure:
                    self.assertIn("which STEP_E2E_REQUIRE_TOOLS=1 requires", str(failure))
                else:
                    self.fail("set up without a step-robot")
            with patch.dict(os.environ, {"STEP_E2E_REQUIRE_TOOLS": ""}):
                with self.assertRaises(unittest.SkipTest):
                    case.setUp()


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0], "-v"])
