# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Exercise launcher ownership with a fake Docker executable; no daemon needed."""

import json
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FAKE_DOCKER = r"""#!/usr/bin/env python3
import fcntl, json, os, sys, time
from pathlib import Path
args = sys.argv[1:]
with open(os.environ["FAKE_DOCKER_LOG"], "a") as output:
    output.write(json.dumps(args) + "\n")
mode = os.environ.get("FAKE_DOCKER_MODE", "success")
if args[0] != "compose":
    if mode == "daemon-failure":
        sys.exit(125)
    if args[0] == "run" and any(arg.endswith(":/coverage") for arg in args):
        sys.exit(23 if mode == "coverage-failure" else 0)
    if args[0] == "run":
        if mode == "project-lock-check":
            descriptor = int(os.environ["STEP_E2E_PROJECT_LOCK_FD"])
            actual = os.fstat(descriptor)
            expected = Path(os.environ["FAKE_PROJECT_LOCK"]).stat()
            if (actual.st_dev, actual.st_ino) != (expected.st_dev, expected.st_ino):
                sys.exit(102)
            with open(os.environ["FAKE_PROJECT_LOCK"], "a") as competing:
                try:
                    fcntl.flock(competing, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    pass
                else:
                    sys.exit(103)
        if mode == "build-failure":
            sys.exit(101)
        # Emulate the build container's install(1): each file in /out becomes a
        # new inode that a concurrent reader can observe half-written.
        mounts = [args[i + 1] for i, arg in enumerate(args) if arg == "--volume"]
        (out,) = [mount[: -len(":/out")] for mount in mounts if mount.endswith(":/out")]
        for name in ("windmill", "step-cli"):
            binary = Path(out, name)
            binary.unlink(missing_ok=True)
            with binary.open("w") as stream:
                stream.write("new ")
                stream.flush()
                if mode == "held-build" and name == "windmill":
                    Path(os.environ["FAKE_START_MARKER"]).touch()
                    while not Path(os.environ["FAKE_RELEASE_MARKER"]).exists():
                        time.sleep(0.01)
                stream.write(name)
            binary.chmod(0o755)
        sys.exit(0)
    kind = "container" if args[0] == "ps" else args[0]
    if mode == "collision-" + kind:
        print("owned-by-another-run")
    sys.exit(0)
with open(os.environ["FAKE_DOCKER_ENV_LOG"], "a") as output:
    output.write(json.dumps({name: os.environ.get(name) for name in (
        "STEP_E2E_BIN_DIR", "STEP_E2E_OUTPUT_DIR"
    )}) + "\n")
if "up" in args and mode == "held-start":
    Path(os.environ["FAKE_START_MARKER"]).touch()
    while not Path(os.environ["FAKE_RELEASE_MARKER"]).exists():
        time.sleep(0.01)
if "build" in args and mode == "image-failure":
    sys.exit(17)
if "up" in args and mode == "partial-start":
    sys.exit(19)
if args[-2:] == ["driver", "test"] and mode == "journeys-failure":
    sys.exit(7)
"""


class RunSafety(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="step-e2e-run-test-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        script = self.root / "scripts/e2e/run.sh"
        script.parent.mkdir(parents=True)
        shutil.copyfile(ROOT / "scripts/e2e/run.sh", script)
        script.chmod(0o755)
        shutil.copyfile(ROOT / "scripts/e2e/build.sh", script.parent / "build.sh")
        (script.parent / "build.sh").chmod(0o755)
        shutil.copyfile(
            ROOT / "scripts/e2e/project_lock.py", script.parent / "project_lock.py"
        )
        devcontainer = self.root / ".devcontainer"
        devcontainer.mkdir()
        (devcontainer / ".env.development").write_text("# synthetic test environment\n")
        self.docker = self.root / "docker"
        self.docker.write_text(FAKE_DOCKER)
        self.docker.chmod(0o755)
        self.log = self.root / "docker.jsonl"
        self.environment_log = self.root / "docker-env.jsonl"
        self.env = dict(os.environ)
        for name in (
            "STEP_E2E_PROJECT",
            "STEP_E2E_OUTPUT_DIR",
            "STEP_E2E_RUN_TOKEN",
            "STEP_E2E_BIN_DIR",
            "STEP_E2E_CARGO_TARGET",
            "STEP_E2E_CARGO_HOME",
            "STEP_E2E_COVERAGE",
            "STEP_E2E_COMPOSE_OVERLAY",
            "STEP_E2E_IMAGES",
            "STEP_E2E_BUILD_CACHE",
            "STEP_E2E_BUILD_CACHE_READ",
            "STEP_E2E_BUILD_CACHE_WRITE",
        ):
            self.env.pop(name, None)
        self.env.update(
            DOCKER=str(self.docker),
            FAKE_DOCKER_LOG=str(self.log),
            FAKE_DOCKER_ENV_LOG=str(self.environment_log),
        )

    def project(self, name):
        """A Compose project name of this test alone.

        The launchers lock each project under /tmp, whatever the checkout or
        TMPDIR, so a fixed name collides with the same test run at the same
        time from another checkout (the OVCS and 10.1 suites side by side):
        the second run then fails as "already claimed" before Docker is ever
        called. The temporary root's random name keeps every run apart.
        """
        return f"{name}-{self.root.name.lower()}"

    def run_script(self, *args, **environment):
        return subprocess.run(
            [str(self.root / "scripts/e2e/run.sh"), *args],
            env={**self.env, **environment},
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )

    def calls(self):
        return (
            [json.loads(line) for line in self.log.read_text().splitlines()]
            if self.log.exists()
            else []
        )

    def build_calls(self):
        return [args for args in self.calls() if args[0] == "run"]

    def compose_calls(self, verb):
        return [args for args in self.calls() if args[0] == "compose" and verb in args]

    def run_browser_script(self, **environment):
        script = self.root / "scripts/e2e/run-browser-trustees.sh"
        shutil.copyfile(ROOT / "scripts/e2e/run-browser-trustees.sh", script)
        script.chmod(0o755)
        return subprocess.run(
            [str(script), "--skip-images", "--skip-build"],
            env={**self.env, **environment},
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )

    def run_server_custody_script(self, **environment):
        script = self.root / "scripts/e2e/run-server-custody.sh"
        shutil.copyfile(ROOT / "scripts/e2e/run-server-custody.sh", script)
        script.chmod(0o755)
        module = self.root / "scripts/dev/mode/checkout.py"
        module.parent.mkdir(parents=True)
        shutil.copyfile(ROOT / "scripts/dev/mode/checkout.py", module)
        (self.root / ".devcontainer/.env").write_text("# synthetic checkout\n")
        dist = self.root / "packages/admin-portal/dist"
        (dist / "wbraid-trustee").mkdir(parents=True)
        (dist / "index.html").touch()
        (dist / "wbraid-trustee/index_bg.wasm").touch()
        return subprocess.run(
            [str(script), "--skip-images", "--skip-build", "--skip-ui-build"],
            env={**self.env, **environment},
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )

    def test_server_custody_collision_preserves_existing_project(self):
        result = self.run_server_custody_script(
            STEP_E2E_PROJECT=self.project("custody-collision-") + self.root.name.lower(),
            FAKE_DOCKER_MODE="collision-container",
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("already has", result.stderr)
        self.assertEqual(self.compose_calls("up"), [])
        self.assertEqual(self.compose_calls("down"), [])

    def test_server_custody_failed_journey_cleans_owned_controller_and_backend(self):
        result = self.run_server_custody_script(
            STEP_E2E_PROJECT=self.project("custody-failure-") + self.root.name.lower(),
            FAKE_DOCKER_MODE="journeys-failure",
        )
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertEqual(len(self.compose_calls("down")), 1)
        stops = [call for call in self.calls() if call[0] == "stop"]
        self.assertEqual(len(stops), 1)
        self.assertTrue(stops[0][1].endswith("-server-custody"))
        self.assertFalse(list((self.root / ".cache/backend-e2e").glob("*/.owned-*")))

    def test_browser_collision_and_stale_marker_preserve_existing_project(self):
        output = self.root / "prior-browser-output"
        output.mkdir()
        (output / ".owned-old-run").write_text(self.project("other-persons-stack") + "\n")
        for kind in ("container", "network", "volume"):
            with self.subTest(kind=kind):
                self.log.unlink(missing_ok=True)
                result = self.run_browser_script(
                    STEP_E2E_PROJECT=self.project("other-persons-stack"),
                    STEP_E2E_OUTPUT_DIR=str(output),
                    STEP_E2E_RUN_TOKEN="old-run",
                    FAKE_DOCKER_MODE="collision-" + kind,
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("already has", result.stderr)
                self.assertEqual(self.compose_calls("up"), [])
                self.assertEqual(self.compose_calls("down"), [])
                self.assertEqual(
                    (output / ".owned-old-run").read_text(),
                    self.project("other-persons-stack") + "\n",
                )

    def test_browser_partial_backend_start_is_owned_and_cleaned_up(self):
        result = self.run_browser_script(
            STEP_E2E_PROJECT=self.project("partial-browser-") + self.root.name.lower(),
            FAKE_DOCKER_MODE="partial-start",
        )
        self.assertEqual(result.returncode, 19, result.stderr)
        self.assertEqual(len(self.compose_calls("up")), 1)
        self.assertEqual(len(self.compose_calls("down")), 1)
        self.assertFalse(list((self.root / ".cache/backend-e2e").glob("*/.owned-*")))

    def test_optional_overlay_is_last_for_startup_and_cleanup(self):
        overlay = self.root / "manual override.yml"
        overlay.write_text("services: {}\n")
        result = self.run_script(
            "--skip-images", "--skip-build", STEP_E2E_COMPOSE_OVERLAY=str(overlay)
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        for call in self.compose_calls("up") + self.compose_calls("down"):
            files = [call[i + 1] for i, arg in enumerate(call) if arg == "-f"]
            self.assertEqual(files[-1], str(overlay))

    def test_several_overlays_apply_in_order_for_startup_and_cleanup(self):
        first, second = self.root / "portal overlay.yml", self.root / "issuer.yml"
        for overlay in (first, second):
            overlay.write_text("services: {}\n")
        result = self.run_script("--skip-images", "--skip-build", STEP_E2E_COMPOSE_OVERLAY=f"{first}:{second}")
        self.assertEqual(result.returncode, 0, result.stderr)
        for call in self.compose_calls("up") + self.compose_calls("down"):
            files = [call[i + 1] for i, arg in enumerate(call) if arg == "-f"]
            self.assertEqual(files[-2:], [str(first), str(second)])
        missing = self.run_script("--skip-images", "--skip-build",
                                  STEP_E2E_COMPOSE_OVERLAY=f"{first}:{self.root / 'missing.yml'}")  # fmt: skip
        self.assertEqual(missing.returncode, 2, missing.stderr)
        self.assertIn("STEP_E2E_COMPOSE_OVERLAY", missing.stderr)

    def test_missing_optional_overlay_fails_before_docker(self):
        result = self.run_script(
            "--skip-images",
            "--skip-build",
            STEP_E2E_COMPOSE_OVERLAY=str(self.root / "missing.yml"),
        )
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("STEP_E2E_COMPOSE_OVERLAY", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_build_cache_overlay_imports_scopes_and_exports_one(self):
        output = self.root / "out"
        result = self.run_script(
            "--build-only",
            "--skip-build",
            STEP_E2E_OUTPUT_DIR=str(output),
            STEP_E2E_IMAGES="minio keycloak",
            STEP_E2E_BUILD_CACHE="ghcr.io/Owner/cache",
            STEP_E2E_BUILD_CACHE_READ="feat/x ovcs",
            STEP_E2E_BUILD_CACHE_WRITE="release/1.2",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        [build] = self.compose_calls("build")
        files = [build[i + 1] for i, arg in enumerate(build) if arg == "-f"]
        self.assertEqual(files[-1], str(output / "build-cache.yml"))
        overlay = (output / "build-cache.yml").read_text()
        self.assertIn("type=registry,ref=ghcr.io/owner/cache:keycloak-feat-x\n", overlay)
        self.assertIn("type=registry,ref=ghcr.io/owner/cache:minio-ovcs\n", overlay)
        self.assertIn(
            "type=registry,ref=ghcr.io/owner/cache:minio-release-1.2,mode=max,ignore-error=true",
            overlay,
        )

    def test_build_cache_without_write_scope_only_imports(self):
        output = self.root / "out"
        result = self.run_script(
            "--build-only",
            "--skip-build",
            STEP_E2E_OUTPUT_DIR=str(output),
            STEP_E2E_BUILD_CACHE="ghcr.io/owner/cache",
            STEP_E2E_BUILD_CACHE_READ="ovcs",
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        overlay = (output / "build-cache.yml").read_text()
        self.assertIn("cache_from", overlay)
        self.assertNotIn("cache_to", overlay)

    def test_monitoring_renderer_is_built_and_started_by_default(self):
        # Harvest's monitoring charts need it; without it every widget fails
        # with RENDERER_UNAVAILABLE (meta#15612).
        result = self.run_script("--skip-build")
        self.assertEqual(result.returncode, 0, result.stderr)
        [build] = self.compose_calls("build")
        self.assertIn("monitoring-renderer", build)
        start = self.compose_calls("up")[0]
        self.assertIn("harvest", start)
        self.assertIn("monitoring-renderer", start)

    def test_invalid_build_cache_fails_before_docker(self):
        result = self.run_script(
            "--build-only", "--skip-build", STEP_E2E_BUILD_CACHE="GHCR.io/Owner cache"
        )
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("STEP_E2E_BUILD_CACHE", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_bash_invocation_from_the_script_directory_retains_arguments(self):
        script_directory = self.root / "scripts/e2e"
        result = subprocess.run(
            [
                "bash",
                "run.sh",
                "--keep",
                "--skip-images",
                "--skip-build",
                "-k",
                "cast vote",
            ],
            cwd=script_directory,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(self.compose_calls("up")), 1)
        self.assertEqual(self.compose_calls("down"), [])
        driver = [call for call in self.compose_calls("run") if "test" in call]
        self.assertEqual(len(driver), 1)
        self.assertEqual(driver[0][-3:], ["test", "-k", "cast vote"])

    def test_relative_run_directories_are_resolved_against_the_callers_directory(self):
        caller = self.root / "caller"
        caller.mkdir()
        result = subprocess.run(
            [str(self.root / "scripts/e2e/run.sh"), "--skip-images", "--skip-build"],
            cwd=caller,
            env={
                **self.env,
                "STEP_E2E_BIN_DIR": "binaries here",
                "STEP_E2E_OUTPUT_DIR": "logs/run",
            },
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        output = caller / "logs/run"
        self.assertTrue((caller / "binaries here").is_dir())
        values = dict(
            line.split("=", 1)
            for line in (output / "compose.env").read_text().splitlines()
        )
        self.assertEqual(values["STEP_E2E_BIN_DIR"], str(caller / "binaries here"))
        self.assertEqual(values["STEP_E2E_OUTPUT_DIR"], str(output))
        for call in self.compose_calls("up") + self.compose_calls("down"):
            env_files = [
                call[index + 1]
                for index, value in enumerate(call)
                if value == "--env-file"
            ]
            self.assertEqual(env_files[-1], str(output / "compose.env"))
        self.assertFalse(list(output.glob(".owned-*")))
        environments = [
            json.loads(line) for line in self.environment_log.read_text().splitlines()
        ]
        self.assertTrue(environments)
        for environment in environments:
            self.assertEqual(
                environment,
                {
                    "STEP_E2E_BIN_DIR": str(caller / "binaries here"),
                    "STEP_E2E_OUTPUT_DIR": str(output),
                },
            )

    def test_relative_build_output_is_a_host_bind_mount(self):
        caller = self.root / "caller"
        caller.mkdir()
        for configured in ("bin", ".cache/binaries here"):
            with self.subTest(configured=configured):
                result = subprocess.run(
                    ["bash", str(self.root / "scripts/e2e/build.sh")],
                    cwd=caller,
                    env={**self.env, "STEP_E2E_BIN_DIR": configured},
                    capture_output=True,
                    text=True,
                    timeout=10,
                    check=False,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                build = self.calls()[-1]
                mounts = [
                    build[index + 1]
                    for index, value in enumerate(build)
                    if value == "--volume"
                ]
                (out,) = [mount for mount in mounts if mount.endswith(":/out")]
                # A relative source would silently name a Docker volume instead.
                self.assertTrue(Path(out[: -len(":/out")]).is_absolute(), out)
                published = caller / configured / "windmill"
                self.assertEqual(published.read_text(), "new windmill")

    def test_build_preserves_an_inherited_project_lock_on_either_fixed_descriptor(self):
        for descriptor in (8, 9):
            with self.subTest(descriptor=descriptor):
                result = subprocess.run(
                    [
                        "bash",
                        "-c",
                        f'exec {descriptor}>>"$1"; flock {descriptor}; exec bash "$2"',
                        "project-lock-holder",
                        str(self.root / "project.lock"),
                        str(self.root / "scripts/e2e/build.sh"),
                    ],
                    env={
                        **self.env,
                        "STEP_E2E_PROJECT_LOCK_FD": str(descriptor),
                        "FAKE_PROJECT_LOCK": str(self.root / "project.lock"),
                        "FAKE_DOCKER_MODE": "project-lock-check",
                    },
                    capture_output=True,
                    text=True,
                    timeout=10,
                    check=False,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(
                    (self.root / ".cache/backend-e2e/bin/windmill").read_text(),
                    "new windmill",
                )

    def test_concurrent_builds_take_turns_and_publish_complete_binaries(self):
        binaries = self.root / "shared-bin"
        binaries.mkdir()
        published = binaries / "windmill"
        published.write_text("old windmill")
        running = published.open()  # a service already executing the old binary
        self.addCleanup(running.close)
        started, release = self.root / "started", self.root / "release"
        errors = self.root / "second-build.err"
        build = ["bash", str(self.root / "scripts/e2e/build.sh")]
        environment = {**self.env, "STEP_E2E_BIN_DIR": str(binaries)}
        first = subprocess.Popen(
            build,
            env={
                **environment,
                "FAKE_DOCKER_MODE": "held-build",
                "FAKE_START_MARKER": str(started),
                "FAKE_RELEASE_MARKER": str(release),
            },
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        second = None
        try:
            deadline = time.monotonic() + 5
            while not started.exists() and time.monotonic() < deadline:
                time.sleep(0.01)
            self.assertTrue(started.exists(), "First build never started copying")
            # Mid-copy, a service starting from the shared directory must still
            # find the complete previous binary.
            self.assertEqual(published.read_text(), "old windmill")
            with errors.open("w") as stream:
                second = subprocess.Popen(
                    build, env=environment, stdout=subprocess.DEVNULL, stderr=stream
                )
            deadline = time.monotonic() + 5
            while (
                "another backend E2E build" not in errors.read_text()
                and len(self.build_calls()) < 2
                and time.monotonic() < deadline
            ):
                time.sleep(0.01)
            self.assertEqual(
                len(self.build_calls()), 1, "Second build did not wait its turn"
            )
            self.assertIn("another backend E2E build", errors.read_text())
        finally:
            release.touch()
            stdout, stderr = first.communicate(timeout=10)
            if second is not None:
                second.wait(timeout=10)
        self.assertEqual(first.returncode, 0, stdout + stderr)
        self.assertEqual(second.returncode, 0, errors.read_text())
        self.assertEqual(len(self.build_calls()), 2)
        self.assertEqual(published.read_text(), "new windmill")
        self.assertEqual(running.read(), "old windmill")
        self.assertEqual(
            sorted(path.name for path in binaries.iterdir() if path.name[0] != "."),
            ["step-cli", "windmill"],
        )

    def test_down_requires_an_explicit_project(self):
        result = self.run_script("--down")
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("STEP_E2E_PROJECT", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_default_runs_have_distinct_projects_logs_and_cleanup_only_after_start(
        self,
    ):
        for _ in range(2):
            result = self.run_script("--skip-images", "--skip-build")
            self.assertEqual(result.returncode, 0, result.stderr)
        starts, stops = self.compose_calls("up"), self.compose_calls("down")
        self.assertTrue(self.compose_calls("logs"))
        self.assertEqual(len(starts), 2)
        self.assertEqual(len(stops), 2)
        projects = [args[args.index("--project-name") + 1] for args in starts]
        self.assertEqual(len(set(projects)), 2)
        self.assertEqual(
            projects, [args[args.index("--project-name") + 1] for args in stops]
        )
        all_calls = self.calls()
        for start, stop, project in zip(starts, stops, projects):
            self.assertLess(all_calls.index(start), all_calls.index(stop))
            self.assertTrue(
                (self.root / ".cache/backend-e2e" / project / "compose.env").is_file()
            )

    def test_existing_project_resources_are_never_started_or_removed(self):
        # First prove the fake daemon can complete an ordinary owned run.
        control = self.run_script("--skip-images", "--skip-build")
        self.assertEqual(control.returncode, 0, control.stderr)
        for kind in ("container", "network", "volume"):
            with self.subTest(kind=kind):
                self.log.unlink()
                result = self.run_script(
                    "--skip-images",
                    "--skip-build",
                    STEP_E2E_PROJECT=self.project("other-persons-stack"),
                    FAKE_DOCKER_MODE="collision-" + kind,
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("already has", result.stderr)
                self.assertEqual(self.compose_calls("up"), [])
                self.assertEqual(self.compose_calls("down"), [])

    def test_daemon_inspection_failure_does_not_install_cleanup(self):
        result = self.run_script(
            "--skip-images", "--skip-build", FAKE_DOCKER_MODE="daemon-failure"
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.compose_calls("up"), [])
        self.assertEqual(self.compose_calls("down"), [])

    def test_partial_start_is_owned_and_cleaned_up(self):
        result = self.run_script(
            "--skip-images",
            "--skip-build",
            STEP_E2E_PROJECT=self.project("partial-stack"),
            FAKE_DOCKER_MODE="partial-start",
        )
        self.assertEqual(result.returncode, 19, result.stderr)
        self.assertEqual(len(self.compose_calls("up")), 1)
        self.assertEqual(len(self.compose_calls("down")), 1)
        self.assertFalse(
            list((self.root / ".cache/backend-e2e/partial-stack").glob(".owned-*"))
        )

    def test_concurrent_project_claim_refuses_start_and_down_across_checkouts(self):
        project = "concurrent-" + self.root.name.lower()
        started = self.root / "started"
        release = self.root / "release"
        process = subprocess.Popen(
            [str(self.root / "scripts/e2e/run.sh"), "--skip-images", "--skip-build"],
            env={
                **self.env,
                "STEP_E2E_PROJECT": project,
                "FAKE_DOCKER_MODE": "held-start",
                "FAKE_START_MARKER": str(started),
                "FAKE_RELEASE_MARKER": str(release),
            },
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            deadline = time.monotonic() + 5
            while not started.exists() and time.monotonic() < deadline:
                time.sleep(0.01)
            self.assertTrue(started.exists(), "First launcher never reached compose up")
            # A different checkout/output directory must contend on the same lock.
            second_root = self.root / "second-checkout"
            shutil.copytree(self.root / "scripts", second_root / "scripts")
            shutil.copytree(self.root / ".devcontainer", second_root / ".devcontainer")
            for arguments in (("--skip-images", "--skip-build"), ("--down",)):
                with self.subTest(arguments=arguments):
                    prior = self.calls()
                    result = subprocess.run(
                        [str(second_root / "scripts/e2e/run.sh"), *arguments],
                        env={**self.env, "STEP_E2E_PROJECT": project},
                        capture_output=True,
                        text=True,
                        timeout=5,
                        check=False,
                    )
                    self.assertNotEqual(result.returncode, 0, result.stderr)
                    self.assertIn("already claimed", result.stderr)
                    self.assertEqual(self.calls(), prior)
        finally:
            release.touch()
            stdout, stderr = process.communicate(timeout=10)
        self.assertEqual(process.returncode, 0, stdout + stderr)
        self.assertEqual(len(self.compose_calls("up")), 1)
        self.assertEqual(len(self.compose_calls("down")), 1)
        # Completion releases the lock, including after ordinary owned cleanup.
        result = self.run_script(
            "--skip-images", "--skip-build", STEP_E2E_PROJECT=project
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_ci_uploads_results_only_for_runs_that_reached_compose_up(self):
        marker = ".compose-started"
        workflow = (ROOT / ".github/workflows/backend-e2e.yml").read_text()
        upload = workflow[workflow.index("name: Upload journey results") :]
        self.assertIn(f"hashFiles('.cache/backend-e2e/run/{marker}') != ''", upload)
        # Excluded, so a started run without any results still fails the upload.
        self.assertIn(f"!.cache/backend-e2e/run/{marker}", upload)
        self.assertIn("if-no-files-found: error", upload)
        output = self.root / "results"
        for mode, arguments, status in (
            ("daemon-failure", ("--skip-images", "--skip-build"), 125),
            ("image-failure", ("--skip-build",), 17),
            ("build-failure", ("--skip-images",), 101),
            ("partial-start", ("--skip-images", "--skip-build"), 19),
            ("success", ("--skip-images", "--skip-build"), 0),
        ):
            with self.subTest(mode=mode):
                output.mkdir(exist_ok=True)
                (output / marker).write_text("left by an earlier run\n")
                result = self.run_script(
                    *arguments,
                    STEP_E2E_PROJECT=self.project(mode),
                    STEP_E2E_OUTPUT_DIR=str(output),
                    FAKE_DOCKER_MODE=mode,
                )
                self.assertEqual(result.returncode, status, result.stderr)
                if status in (0, 19):
                    self.assertEqual((output / marker).read_text(), self.project(mode) + "\n")
                else:
                    self.assertFalse((output / marker).exists())

    def test_coverage_is_merged_after_services_stop_without_hiding_failures(self):
        overlay = str(self.root / ".devcontainer/docker-compose-ci-coverage.yml")
        output = self.root / "coverage-run"
        for mode, status in (
            ("success", 0),
            ("coverage-failure", 23),
            ("journeys-failure", 7),
        ):
            with self.subTest(mode=mode):
                self.log.unlink(missing_ok=True)
                stale = output / "coverage/profiles/windmill-old.profraw"
                stale.parent.mkdir(parents=True, exist_ok=True)
                stale.write_text("an earlier run")
                result = self.run_script(
                    "--skip-images",
                    "--skip-build",
                    STEP_E2E_COVERAGE="1",
                    STEP_E2E_PROJECT=self.project("coverage-") + mode,
                    STEP_E2E_OUTPUT_DIR=str(output),
                    FAKE_DOCKER_MODE=mode,
                )
                self.assertEqual(result.returncode, status, result.stderr)
                calls = self.calls()
                (up,) = self.compose_calls("up")
                (stop,) = self.compose_calls("stop")
                (down,) = self.compose_calls("down")
                (report,) = [
                    args
                    for args in calls
                    if args[0] == "run" and f"{output}/coverage:/coverage" in args
                ]
                self.assertIn(overlay, up)
                # Only the instrumented services wait for a graceful exit.
                services = re.findall(
                    r"^  ([a-z0-9-]+):\n(?:    .*\n)*?      LLVM_PROFILE_FILE:",
                    (ROOT / ".devcontainer/docker-compose-ci-coverage.yml").read_text(),
                    re.MULTILINE,
                )
                self.assertEqual(
                    sorted(stop[stop.index("stop") + 3 :]),
                    sorted(set(services) - {"driver"}),
                )
                # Profiles are complete only once the services have stopped.
                self.assertLess(calls.index(up), calls.index(stop))
                self.assertLess(calls.index(stop), calls.index(report))
                self.assertLess(calls.index(report), calls.index(down))
                binaries = self.root / ".cache/backend-e2e/bin-coverage"
                self.assertIn(f"{binaries}:/opt/step-e2e/bin:ro", report)
                self.assertTrue((output / "coverage/profiles").is_dir())
                self.assertFalse(stale.exists())
        self.log.unlink()
        result = self.run_script("--keep", "--skip-images", STEP_E2E_COVERAGE="1")
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("--keep", result.stderr)
        self.assertEqual(self.calls(), [])
        # Ordinary runs neither load the overlay nor stop services for a report.
        result = self.run_script("--skip-images", "--skip-build")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn(overlay, self.compose_calls("up")[0])
        self.assertEqual(self.compose_calls("stop"), [])
        self.assertEqual(self.build_calls(), [])

    def test_keep_can_be_removed_by_an_explicit_down(self):
        result = self.run_script(
            "--keep", "--skip-images", "--skip-build", STEP_E2E_PROJECT=self.project("kept-stack")
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.compose_calls("down"), [])
        result = self.run_script("--down", STEP_E2E_PROJECT=self.project("kept-stack"))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(self.compose_calls("down")), 1)



BATTERY_DOCKER = r"""#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
args = sys.argv[1:]
with open(os.environ["FAKE_DOCKER_LOG"], "a") as output:
    output.write(json.dumps({"args": args, "jwks": os.environ.get("AWS_S3_JWKS_CACHE_POLICY"),
                             "tag": os.environ.get("STEP_E2E_IMAGE_TAG")}) + "\n")
mode = os.environ.get("FAKE_DOCKER_MODE", "success")
if mode == "lock-check":
    # Every Docker call runs while the run holds its project lock; where the descriptor is
    # inherited (run.sh, build.sh) it is the lock file itself.
    import fcntl
    if os.environ.get("STEP_E2E_PROJECT_LOCK_FD"):
        try:
            actual = os.fstat(int(os.environ["STEP_E2E_PROJECT_LOCK_FD"]))
        except OSError:
            actual = None
        expected = Path(os.environ["FAKE_PROJECT_LOCK"]).stat()
        if actual is not None and (actual.st_dev, actual.st_ino) != (expected.st_dev, expected.st_ino):
            sys.exit(102)
    with open(os.environ["FAKE_PROJECT_LOCK"], "a") as competing:
        try:
            fcntl.flock(competing, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            pass
        else:
            sys.exit(103)
# Like the real base file, every Compose call needs .devcontainer/.env.
if args[0] == "compose" and not Path(os.environ["FAKE_DOCKER_ROOT"], ".devcontainer/.env").exists():
    print("env file .devcontainer/.env not found", file=sys.stderr)
    sys.exit(15)
if args[0] == "compose" and "config" in args and mode == "config-failure":
    print("invalid compose project", file=sys.stderr)
    sys.exit(15)
if args[0] == "info":
    print(os.environ["FAKE_DOCKER_ROOT"])
elif args[0] == "run":
    if mode == "build-failure":
        sys.exit(101)
    mounts = [args[i + 1] for i, arg in enumerate(args) if arg == "--volume"]
    (out,) = [mount[: -len(":/out")] for mount in mounts if mount.endswith(":/out")]
    for name in os.environ.get("FAKE_BUILT", "").split():
        Path(out, name).write_text(name)
        Path(out, name).chmod(0o755)
elif args[0] == "image" and mode == "no-images":
    sys.exit(1)
elif args[0] == "kill" and mode == "overrun":
    # The watchdog's SIGINT reaches the lane's runner, which stops after its running case.
    Path(os.environ["FAKE_DOCKER_ROOT"], "interrupted").write_text(" ".join(args))
elif args[0] == "kill" and mode == "ended":
    # The lane's container is already gone: the interrupt reaches nothing.
    sys.exit(1)
elif args[0] in ("ps", "network", "volume") and mode == "collision":
    print("owned-by-another-run")
elif args[0] == "compose" and "ps" in args and mode == "sampled" and "--quiet" in args:
    # The stack's running containers: harvest has none.
    service = args[-1]
    if service != "harvest":
        print("id-" + service)
elif args[0] == "compose" and "ps" in args and mode == "sampled" and "{{.Service}} {{.ID}}" in args:
    for service in ("windmill", "graphql-engine", "beat"):
        print(service, "id-" + service)
elif args[0] == "compose" and "config" in args:
    tag = os.environ.get("STEP_E2E_IMAGE_TAG", "local")
    runtime = {"image": "runtime:local"}
    services = {name: dict(runtime) for name in os.environ["FAKE_SERVICES"].split()}
    services["harvest"] = {"image": "runtime:local", "build": {"context": "."}}
    services["graphql-engine"] = {"image": "hasura/graphql-engine"}
    services["driver"] = dict(runtime)
    if any("robot-portal" in arg for arg in args):
        for name in ("voting-portal", "admin-portal"):
            services[name] = {"image": f"step-backend-e2e-{name}:{tag}", "build": {"context": "."}}
        services["portal-browser"] = {"image": "playwright", "depends_on": {"voting-portal": {}}}
    print(json.dumps({"services": services}))
elif args[0] == "compose" and "run" in args and "bootstrap" in args and mode == "bootstrap-failure":
    sys.exit(9)
elif args[0] == "compose" and "run" in args and "--outputdir" in args and mode == "no-output":
    sys.exit(0)
elif args[0] == "compose" and "run" in args and "--outputdir" in args:
    lane = args[args.index("--outputdir") + 1].rsplit("/", 1)[1]
    if mode == "ended":
        # A lane that ends just after its budget: the watchdog's interrupt finds no container.
        import time
        time.sleep(3)
    if mode == "overrun":
        # A lane that runs until the watchdog interrupts it, then passes every case it ran.
        import time
        interrupted = Path(os.environ["FAKE_DOCKER_ROOT"], "interrupted")
        Path(os.environ["FAKE_DOCKER_ROOT"], "lane-started").write_text(str(os.getpid()))
        deadline = time.monotonic() + 25
        while not interrupted.exists() and time.monotonic() < deadline:
            time.sleep(0.05)
    output = Path(os.environ["STEP_E2E_OUTPUT_DIR"], "robot", lane, "output.xml")
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text('<robot><statistics><total><stat pass="%s" fail="0" skip="0">All Tests'
                      '</stat></total></statistics></robot>' % os.environ.get("FAKE_LANE_SELECTED", "1"))
    sys.exit(1 if mode == "lane-failure" else 0)
"""
# python3 logs every module it is asked to run (pip, robot, rebot...) and runs nothing else
# than the project lock, which run.sh shares with the battery.
FAKE_PYTHON = r"""#!/bin/sh
case "$1" in
    -m) echo "$*" >> "$FAKE_PYTHON_LOG"; exit 0 ;;
esac
exec "$FAKE_REAL_PYTHON" "$@"
"""
# The host's step-robot (STEP_E2E_STEP_ROBOT): a dry run writes Robot's output statistics with
# FAKE_SELECTED cases (default 1) passed, FAKE_EMPTY_LANE's none (its --name); the checks and
# reports only log their arguments; the
# selection, product, seed, image plan, retry and tree tag are the real step-robot's.
FAKE_STEP_ROBOT = r"""#!/bin/sh
echo "$*" >> "$FAKE_PYTHON_LOG"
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
            mkdir -p "$(dirname "$output")"
            printf '<robot><statistics><total><stat pass="%s" fail="0" skip="0">All Tests</stat></total></statistics></robot>' \
                "$selected" > "$output"
        fi
        exit 0 ;;
    check-harness|coverage|scan-artifacts|--version) exit 0 ;;
esac
exec "$FAKE_REAL_STEP_ROBOT" "$@"
"""


def real_step_robot():
    """The step-robot the battery tests delegate the real tools to, or None."""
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


class BatteryRunSafety(unittest.TestCase):
    """scripts/e2e/run-battery.sh over OVCS's run.sh, with fake Docker, Python and step-robot.

    The harness tools are step-robot subcommands: a built step-robot (STEP_E2E_STEP_ROBOT, else
    packages/target/debug/step-robot) runs those the fake does not stand in for.
    """

    # Every tool scripts/e2e/robot/battery/common/core-tools.txt names, as build.sh installs them.
    TOOLS = [name.removeprefix("bin:")
             for line in (ROOT / "scripts/e2e/robot/battery/common/core-tools.txt").read_text().splitlines()
             if line.strip() and not line.startswith("#")
             for name in line.split()[2].split(",")]  # fmt: skip

    def setUp(self):
        real = real_step_robot()
        if real is None:
            lacking(self, "a built step-robot: STEP_E2E_STEP_ROBOT or packages/target/debug/step-robot")
        temporary = tempfile.TemporaryDirectory(prefix="step-e2e-battery-test-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        e2e = self.root / "scripts/e2e"
        e2e.mkdir(parents=True)
        for name in ("run.sh", "run-battery.sh", "build.sh", "free_space.sh"):
            shutil.copyfile(ROOT / "scripts/e2e" / name, e2e / name)
            (e2e / name).chmod(0o755)
        shutil.copyfile(ROOT / "scripts/e2e/project_lock.py", e2e / "project_lock.py")
        self.step_robot = self.root / "fake-step-robot"
        self.step_robot.write_text(FAKE_STEP_ROBOT)
        self.step_robot.chmod(0o755)
        battery = e2e / "robot/battery"
        for directory in ("common", "coverage", "ballot", "tally", "portal"):
            (battery / directory).mkdir(parents=True)
        shutil.copyfile(ROOT / "scripts/e2e/robot/battery/common/core-tools.txt",
                        battery / "common/core-tools.txt")  # fmt: skip
        (e2e / "product").write_text("ovcs\n")
        (battery / "ballot/packed-codec.robot").write_text("*** Test Cases ***\n")
        (e2e / "robot/plurality.robot").write_text("*** Test Cases ***\n")
        devcontainer = self.root / ".devcontainer"
        devcontainer.mkdir()
        (devcontainer / ".env.development").write_text("# synthetic test environment\n")
        (devcontainer / "docker-compose-robot-portal.yml").write_text("services: {}\n")
        (devcontainer / "docker-compose-robot-credential-issuer.yml").write_text("services: {}\n")
        (devcontainer / "docker-compose-robot-benchmark.yml").write_text("services: {}\n")
        bin_dir = self.root / "fakebin"
        bin_dir.mkdir()
        (bin_dir / "python3").write_text(FAKE_PYTHON)
        (bin_dir / "python3").chmod(0o755)
        self.docker = bin_dir / "docker"
        self.docker.write_text(BATTERY_DOCKER)
        self.docker.chmod(0o755)
        self.log = self.root / "docker.jsonl"
        self.python_log = self.root / "python.log"
        # The host's Cargo settings stay out: with CARGO_TARGET_DIR exported (as a parallel
        # cargo build or a verification script has it) the script would run the host's real
        # step-robot from that directory instead of the fake cargo's.
        self.env = {k: v for k, v in os.environ.items()
                    if not k.startswith("STEP_E2E_") and not k.startswith("STEP_ROBOT_")
                    and k not in ("AWS_S3_JWKS_CACHE_POLICY", "CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR")}  # fmt: skip
        services = re.search(r"^SERVICES=\(\n(.*?)\n\)", (ROOT / "scripts/e2e/run.sh").read_text(),
                             re.MULTILINE | re.DOTALL).group(1).split()  # fmt: skip
        self.env.update(
            PATH=f"{bin_dir}:{os.environ['PATH']}",
            DOCKER=str(self.docker),
            FAKE_DOCKER_LOG=str(self.log),
            FAKE_PYTHON_LOG=str(self.python_log),
            FAKE_REAL_PYTHON=sys.executable,
            FAKE_REAL_STEP_ROBOT=real,
            STEP_E2E_STEP_ROBOT=str(self.step_robot),
            FAKE_DOCKER_ROOT=str(self.root),
            FAKE_SERVICES=" ".join(services),
            FAKE_BUILT=" ".join(self.TOOLS),
            STEP_E2E_MIN_FREE_GB="0",
        )
        # A previous build's step-robot, for the runs that pass --skip-build.
        built = self.root / ".cache/backend-e2e/bin"
        built.mkdir(parents=True)
        (built / "step-robot").write_text("#!/bin/sh\n")
        (built / "step-robot").chmod(0o755)

    def run_battery(self, *args, script="run-battery.sh", **environment):
        return subprocess.run([str(self.root / "scripts/e2e" / script), *args],
                              env={**self.env, **environment}, capture_output=True,
                              text=True, timeout=30, check=False)  # fmt: skip

    def project(self, name):
        """A Compose project name of this test alone.

        The launchers lock each project under /tmp, whatever the checkout or
        TMPDIR, so a fixed name collides with the same test run at the same
        time from another checkout (the OVCS and 10.1 suites side by side):
        the second run then fails as "already claimed" before Docker is ever
        called. The temporary root's random name keeps every run apart.
        """
        return f"{name}-{self.root.name.lower()}"

    def calls(self):
        if not self.log.exists():
            return []
        return [json.loads(line) for line in self.log.read_text().splitlines()]

    def compose(self, verb):
        return [c["args"] for c in self.calls() if c["args"][0] == "compose" and verb in c["args"]]

    def robot_lanes(self):
        return [a[a.index("--outputdir") + 1].rsplit("/", 1)[1]
                for a in self.compose("run") if "--outputdir" in a]  # fmt: skip

    def lane_run(self):
        (lane,) = [a for a in self.compose("run") if "--outputdir" in a]
        return lane

    def test_the_core_lane_claims_runs_and_releases_without_a_stack(self):
        result = self.run_battery("--lanes", "core", "--paths", "ballot", STEP_E2E_PROJECT=self.project("battery-core"))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.compose("up"), [])
        self.assertEqual(self.robot_lanes(), ["core"])
        lane = self.lane_run()
        self.assertIn("--no-deps", lane)
        # step-robot runs the lane: no Robot Framework or Python libraries are mounted.
        self.assertEqual(lane[lane.index("--entrypoint") + 1], "/opt/step-e2e/bin/step-robot")
        self.assertEqual(lane[lane.index("--explorer") + 1], "/out/robot/core/explorer")
        self.assertFalse(any("/opt/robot-framework" in arg for arg in lane))
        self.assertEqual(lane[-1], "scripts/e2e/robot/battery/ballot")
        self.assertEqual(lane[lane.index("--include") + 1], "lane-core")
        builds = [c for c in self.calls() if c["args"][0] == "run"]
        self.assertEqual(len(builds), 1)
        self.assertIn("STEP_E2E_BINARIES=battery", builds[0]["args"])
        # Only the runtime image the tools build in.
        (image_build,) = self.compose("build")
        self.assertEqual(image_build[-1], "harvest")
        self.assertEqual(len(self.compose("down")), 1)
        output = self.root / ".cache/backend-e2e/battery-core"
        self.assertFalse(list(output.glob(".owned-*")))
        self.assertFalse((output / ".battery-run").exists())

    def test_stack_lanes_start_through_run_sh_and_tear_down_once(self):
        result = self.run_battery("--lanes", "core,stack", "--paths", "ballot,tally",
                                  "--skip-images", STEP_E2E_PROJECT=self.project("battery-stack"))  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        (up,) = self.compose("up")
        self.assertNotIn("voting-portal", up)
        bootstraps = [a for a in self.compose("run") if a[-1] == "bootstrap"]
        self.assertEqual(len(bootstraps), 1)
        self.assertEqual(self.robot_lanes(), ["core", "stack"])
        # A nested bootstrap must not put raw Compose output into Robot reports.
        self.assertEqual(self.compose("logs"), [])
        self.assertTrue(any("--format" in args and "{{.Service}}" in " ".join(args)
                            for args in self.compose("ps")))
        calls = [c["args"] for c in self.calls()]
        self.assertLess(calls.index(bootstraps[0]), calls.index(self.compose("run")[-1]))
        self.assertEqual(len(self.compose("down")), 1)
        self.assertEqual(self.compose("build"), [])
        # Reusing images still builds both groups of binaries before bootstrap.
        builds = [c["args"] for c in self.calls() if c["args"][0] == "run"]
        self.assertEqual([b[b.index("--env", b.index("STEP_E2E_COVERAGE=0")) + 1] for b in builds],
                         ["STEP_E2E_BINARIES=all", "STEP_E2E_BINARIES=battery"])  # fmt: skip
        self.assertLess(calls.index(builds[-1]), calls.index(up))
        # A full stack run builds the stack's images through run.sh as well.
        self.log.unlink()
        result = self.run_battery("--lanes", "stack", "--paths", "tally", STEP_E2E_PROJECT=self.project("battery-built"))
        self.assertEqual(result.returncode, 0, result.stderr)
        (image_build,) = self.compose("build")
        self.assertIn("harvest", image_build)
        self.assertIn("keycloak", image_build)

    def test_a_clean_ci_runner_builds_the_runtime_before_either_cargo_container(self):
        result = self.run_battery("--lanes", "core,stack,browser", "--build-only",
                                  STEP_E2E_PROJECT=self.project("battery-fresh"))
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = [call["args"] for call in self.calls()]
        (runtime,) = [args for args in self.compose("build") if "harvest" in args]
        binaries = [args for args in calls if args[0] == "run"]
        self.assertEqual(len(binaries), 2)
        for group in ("all", "battery"):
            (build,) = [args for args in binaries if f"STEP_E2E_BINARIES={group}" in args]
            self.assertLess(calls.index(runtime), calls.index(build), group)
        self.assertFalse(self.compose("up"))

    def test_the_browser_lane_adds_the_portal_overlay_and_starts_the_portals(self):
        result = self.run_battery("--lanes", "browser", "--paths", "ballot", "--skip-images",
                                  "--skip-build", STEP_E2E_PROJECT=self.project("battery-browser"))  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        overlay = str(self.root / ".devcontainer/docker-compose-robot-portal.yml")
        ups = self.compose("up")
        self.assertEqual(len(ups), 2)
        self.assertIn(overlay, ups[0])
        self.assertEqual(ups[1][-3:], ["voting-portal", "admin-portal", "portal-browser"])
        lane = self.lane_run()
        self.assertIn("lane-browserANDpr", lane)
        # step-robot runs the browser lane too, and writes its Explorer data as it runs.
        self.assertEqual(lane[lane.index("--entrypoint") + 1], "/opt/step-e2e/bin/step-robot")
        self.assertIn("/out/robot/browser/explorer", lane)
        self.assertIn(overlay, lane)
        self.assertEqual(len(self.compose("down")), 1)
        # No Robot Framework, Playwright package or Python driver check: the browser lane is
        # step-robot's, and portal-browser runs its image's own Playwright server.
        self.assertFalse(any(line.startswith("-m ") for line in self.python_log.read_text().splitlines()))
        self.assertFalse(any("python3" in args for args in self.compose("run")))
        self.assertNotIn("STEP_E2E_ROBOT_LIBRARIES", (self.root / "scripts/e2e/run-battery.sh").read_text())

    def test_a_failing_bootstrap_still_removes_the_stack(self):
        result = self.run_battery("--lanes", "stack", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-boot"), FAKE_DOCKER_MODE="bootstrap-failure")  # fmt: skip
        self.assertEqual(result.returncode, 9, result.stderr)
        self.assertEqual(self.robot_lanes(), [])
        self.assertEqual(len(self.compose("down")), 1)

    def test_a_failing_lane_fails_the_run(self):
        result = self.run_battery("--lanes", "core", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-fail"), FAKE_DOCKER_MODE="lane-failure",
                                  FAKE_BUILT="")  # fmt: skip
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Missing battery tool", result.stderr)
        for tool in self.TOOLS:
            (self.root / ".cache/backend-e2e/bin" / tool).write_text(tool)
            (self.root / ".cache/backend-e2e/bin" / tool).chmod(0o755)
        result = self.run_battery("--lanes", "core", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-fail"), FAKE_DOCKER_MODE="lane-failure")  # fmt: skip
        self.assertEqual(result.returncode, 1)
        self.assertIn("Failed: core", result.stderr)
        self.assertEqual(len(self.compose("down")), 1)

    def test_a_lane_the_watchdog_interrupts_fails_even_when_its_cases_passed(self):
        # Review round 5: past its budget a lane was interrupted, and its cases' outcome alone
        # decided the run: a lane stopped after a passing case passed.
        for tool in self.TOOLS:
            (self.root / ".cache/backend-e2e/bin" / tool).write_text(tool)
            (self.root / ".cache/backend-e2e/bin" / tool).chmod(0o755)
        result = self.run_battery("--lanes", "core", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-overrun"), FAKE_DOCKER_MODE="overrun",
                                  STEP_E2E_LANE_SECONDS="1")  # fmt: skip
        container = self.project("battery-overrun") + "-robot-core"
        self.assertEqual((self.root / "interrupted").read_text(), f"kill --signal INT {container}")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("Lane core used its budget of 1 seconds", result.stderr)
        self.assertIn("Lane core ran past its budget: it fails", result.stderr)
        self.assertIn("Failed: core", result.stderr)
        self.assertEqual(list(self.root.rglob(".lane-overran-*")), [])
        # Within its budget the same lane passes.
        (self.root / "interrupted").write_text("")
        result = self.run_battery("--lanes", "core", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-overrun"), FAKE_DOCKER_MODE="overrun",
                                  STEP_E2E_LANE_SECONDS="60")  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("Failed", result.stderr)
        # Review round 6: the mark was written before the interrupt, so a lane that ended as
        # its budget ran out failed though nothing interrupted it.
        result = self.run_battery("--lanes", "core", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-overrun"), FAKE_DOCKER_MODE="ended",
                                  STEP_E2E_LANE_SECONDS="1")  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Lane core used its budget of 1 seconds", result.stderr)
        self.assertNotIn("ran past its budget", result.stderr)
        self.assertEqual(list(self.root.rglob(".lane-overran-*")), [])

    def test_a_run_interrupted_mid_lane_leaves_no_watchdog_behind(self):
        # Review round 4: a run interrupted mid-lane left the watchdog to kill a container
        # later; finish stops it. The lane's budget passes after the run has ended.
        for tool in self.TOOLS:
            (self.root / ".cache/backend-e2e/bin" / tool).write_text(tool)
            (self.root / ".cache/backend-e2e/bin" / tool).chmod(0o755)
        run = subprocess.Popen([str(self.root / "scripts/e2e/run-battery.sh"), "--lanes", "core", "--skip-images",
                                "--skip-build"], env={**self.env, "STEP_E2E_PROJECT": self.project("battery-stopped"),
                                "FAKE_DOCKER_MODE": "overrun", "STEP_E2E_LANE_SECONDS": "8"},
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)  # fmt: skip
        started = self.root / "lane-started"
        try:
            deadline = time.monotonic() + 30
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
        self.assertEqual([c["args"][:2] for c in self.calls() if c["args"][0] == "kill"], [])

    def test_a_lane_that_writes_no_output_fails_the_run(self):
        # Another lane's cases must not hide a selected lane that ran nothing.
        result = self.run_battery("--lanes", "core", "--skip-images",
                                  STEP_E2E_PROJECT=self.project("battery-silent"), FAKE_DOCKER_MODE="no-output")  # fmt: skip
        self.assertEqual(result.returncode, 1)
        self.assertIn("Failed: core", result.stderr)
        self.assertEqual(len(self.compose("down")), 1)

    def test_the_explorer_records_the_commit_it_is_given(self):
        commit = "0123456789abcdef0123456789abcdef01234567"
        result = self.run_battery("--lanes", "core", "--skip-images",
                                  STEP_E2E_PROJECT=self.project("battery-commit"), STEP_E2E_COMMIT=commit)  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("STEP_E2E_COMMIT=" + commit, self.lane_run())

    def test_a_collision_leaves_the_other_project_alone(self):
        result = self.run_battery("--lanes", "core", "--skip-images", STEP_E2E_PROJECT=self.project("battery-taken"),
                                  FAKE_DOCKER_MODE="collision")  # fmt: skip
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("already has", result.stderr)
        self.assertEqual(self.robot_lanes(), [])
        self.assertEqual(self.compose("down"), [])

    def test_keep_records_the_run_and_down_removes_only_it(self):
        result = self.run_battery("--lanes", "stack", "--keep", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-kept"))  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.compose("down"), [])
        self.assertIn(f"STEP_E2E_PROJECT={self.project('battery-kept')} STEP_E2E_OUTPUT_DIR=", result.stdout)
        self.assertIn("scripts/e2e/run-battery.sh --down", result.stdout)
        again = self.run_battery("--lanes", "stack", "--skip-images", "--skip-build",
                                 STEP_E2E_PROJECT=self.project("battery-kept"))  # fmt: skip
        self.assertNotEqual(again.returncode, 0)
        self.assertIn("retained battery run", again.stderr)
        self.assertEqual(self.run_battery("--down").returncode, 2)
        result = self.run_battery("--down", STEP_E2E_PROJECT=self.project("battery-kept"))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(self.compose("down")), 1)
        self.assertNotEqual(self.run_battery("--down", STEP_E2E_PROJECT=self.project("battery-kept")).returncode, 0)

    def test_run_sh_forwards_the_battery_suite_and_keeps_the_others(self):
        result = self.run_battery("--lanes", "core", "--suite", "battery", "--skip-images",
                                  script="run.sh", STEP_E2E_PROJECT=self.project("battery-forward"))  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.robot_lanes(), ["core"])
        result = self.run_battery("--suite", "robot", "-k", "x", script="run.sh")
        self.assertEqual(result.returncode, 2)
        self.assertIn("-k selects Python journeys", result.stderr)

    def test_the_env_file_is_created_before_compose_and_never_replaced(self):
        env = self.root / ".devcontainer/.env"
        result = self.run_battery("--lanes", "core,browser", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-env"), FAKE_BUILT="")  # fmt: skip
        self.assertNotIn(".env not found", result.stderr)
        self.assertEqual(env.read_text(), "# synthetic test environment\n")
        env.write_text("# the developer's own\n")
        self.run_battery("--lanes", "core", "--skip-images", STEP_E2E_PROJECT=self.project("battery-env2"))
        self.assertEqual(env.read_text(), "# the developer's own\n")

    def test_a_failing_image_plan_stops_the_run_with_its_error(self):
        for args in (["--lanes", "stack", "--skip-build"], ["--lanes", "stack,browser", "--skip-build"],
                     ["--lanes", "stack", "--build-only", "--skip-build", "--save-images",
                      str(self.root / "images")]):  # fmt: skip
            with self.subTest(args=args):
                self.log.unlink(missing_ok=True)
                result = self.run_battery(*args, STEP_E2E_PROJECT=self.project("battery-plan"), FAKE_DOCKER_MODE="config-failure")
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("invalid compose project", result.stderr)
                self.assertEqual(self.compose("up"), [])
                self.assertEqual(self.robot_lanes(), [])
                self.assertEqual([c for c in self.calls() if c["args"][0] == "save"], [])

    def test_nested_run_sh_and_build_sh_inherit_the_project_lock(self):
        import fcntl

        sys.path.insert(0, str(ROOT))
        from scripts.e2e import project_lock

        for lanes, project in (("core", self.project("battery-lock-core")), ("core,stack,browser", self.project("battery-lock-stack"))):
            with self.subTest(lanes=lanes):
                self.log.unlink(missing_ok=True)
                lock = project_lock.lock_path(project)
                result = self.run_battery("--lanes", lanes, STEP_E2E_PROJECT=project,
                                          FAKE_DOCKER_MODE="lock-check", FAKE_PROJECT_LOCK=str(lock))  # fmt: skip
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertTrue([c for c in self.calls() if c["args"][0] == "run"])
                self.assertEqual(len(self.compose("down")), 1)
        self.log.unlink(missing_ok=True)
        # Another holder of the same project keeps it: no Docker call at all.
        lock = project_lock.lock_path(self.project("battery-lock-held"))
        with open(lock, "a") as holder:
            fcntl.flock(holder, fcntl.LOCK_EX)
            result = self.run_battery("--lanes", "core", STEP_E2E_PROJECT=self.project("battery-lock-held"))
        self.assertEqual(result.returncode, 1)
        self.assertIn("already claimed", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_bad_options_lanes_and_paths_are_refused_before_docker(self):
        # Review round 6: read stopped at a newline, so "core<newline>stack" ran core alone.
        for args in (["--lanes", "core,nightly"], ["--lanes", "core\nstack"], ["--lanes", "core, stack"],
                     ["--lanes", "Core"], ["--paths", "missing"], ["--paths", "../ballot"],
                     ["--bogus"], ["--suite", "robot"]):  # fmt: skip
            with self.subTest(args=args):
                self.assertEqual(self.run_battery(*args).returncode, 2)
        self.assertEqual(self.run_battery("--lanes", "core", STEP_E2E_COVERAGE="1").returncode, 2)
        self.assertEqual(self.run_battery("--lanes", "core", STEP_E2E_BATTERY_COVERAGE="lax").returncode, 2)
        self.assertEqual(self.run_battery("--lanes", "core", STEP_E2E_IMAGE_TAG="no/slash").returncode, 2)
        self.assertEqual(self.calls(), [])

    def test_the_dry_run_needs_no_docker_and_no_python(self):
        result = self.run_battery("--dry-run-only")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.calls(), [])
        logged = self.python_log.read_text().splitlines()
        self.assertTrue(any(line.startswith("--dryrun ") for line in logged))
        self.assertIn("check-harness", logged)
        self.assertTrue(any(line.startswith("coverage --report-only") for line in logged))
        self.assertTrue(any(line.startswith("scan-artifacts ") for line in logged))
        self.assertTrue(any(line.startswith("select --require") for line in logged))
        # Neither Robot Framework nor any Python tool: every line is a step-robot call.
        self.assertFalse(any(line.startswith("-m ") for line in logged))

    def dry_runs(self):
        return [line.split() for line in self.python_log.read_text().splitlines()
                if line.startswith("--dryrun ")]  # fmt: skip

    def test_the_dry_run_selects_like_the_lanes_it_was_given(self):
        result = self.run_battery("--dry-run-only", "--lanes", "core,browser", "--paths", "ballot",
                                  "--include", "pr", "--exclude", "slow", "--test", "A case")  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        runs = self.dry_runs()
        self.assertEqual(len(runs), 2)
        core, browser = runs
        self.assertIn("lane-coreANDpr", core)
        self.assertIn("lane-browserANDprANDpr", browser)
        for run in runs:
            self.assertEqual(run[-1], "scripts/e2e/robot/battery/ballot")
            self.assertIn("--runemptysuite", run)
            self.assertEqual(run[run.index("--exclude") + 1], "slow")
            self.assertIn("--test", run)
        self.assertNotIn("scripts/e2e/robot/plurality.robot", sum(runs, []))

    def test_a_dry_run_that_selects_nothing_fails_and_says_why(self):
        result = self.run_battery("--dry-run-only", "--paths", "ballot", "--test", "no such case",
                                  FAKE_SELECTED="0")  # fmt: skip
        self.assertEqual(result.returncode, 1)
        self.assertIn("selected no case", result.stderr)
        self.assertIn("--test 'no such case'", result.stderr)
        result = self.run_battery("--dry-run-only", "--lanes", "stack", "--paths", "ballot",
                                  FAKE_SELECTED="0")  # fmt: skip
        self.assertEqual(result.returncode, 1)
        self.assertIn("--lanes stack --paths ballot", result.stderr)

    def test_each_lane_named_must_select_a_case(self):
        # Review round 4: a lane that selected nothing passed when another lane selected a case.
        result = self.run_battery("--dry-run-only", "--lanes", "core,stack", "--paths", "ballot",
                                  FAKE_EMPTY_LANE="Stack lane")  # fmt: skip
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("selected no case in the stack lane", result.stderr)
        # Without --lanes, a filter may select its cases in any of the lanes.
        result = self.run_battery("--dry-run-only", "--paths", "ballot", FAKE_EMPTY_LANE="Stack lane")
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_lane_list_of_only_commas_runs_nothing_and_fails(self):
        for lanes in (",", ",,"):
            result = self.run_battery("--dry-run-only", "--lanes", lanes)
            self.assertEqual(result.returncode, 2, lanes)
            self.assertIn("names no lane", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_a_lane_list_with_spaces_is_refused_rather_than_dropping_a_lane(self):
        # Review round 5: "core, stack" ran core alone, since " stack" matched no lane.
        for lanes in ("core, stack", " core", "core ,stack", " , ", "core,stack "):
            result = self.run_battery("--dry-run-only", "--lanes", lanes)
            self.assertEqual(result.returncode, 2, (lanes, result.stderr))
            self.assertIn("without spaces", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_a_shard_that_selects_nothing_fails_even_unfiltered(self):
        # Caught by the lanes' dry runs, before any build or Docker call.
        result = self.run_battery("--lanes", "stack", "--paths", "ballot",
                                  STEP_E2E_PROJECT=self.project("battery-empty"), FAKE_SELECTED="0")  # fmt: skip
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("--lanes stack --paths ballot selected no case", result.stderr)
        self.assertEqual(self.calls(), [])
        # And by the lanes' own outputs, should a real run still select nothing.
        result = self.run_battery("--lanes", "core", "--paths", "ballot", "--skip-images",
                                  STEP_E2E_PROJECT=self.project("battery-empty"), FAKE_LANE_SELECTED="0")  # fmt: skip
        self.assertEqual(result.returncode, 1)
        self.assertIn("Failed: empty-selection", result.stderr)
        self.assertEqual(len(self.compose("down")), 1)

    def test_the_plurality_lane_records_its_electorate(self):
        result = self.run_battery("--lanes", "plurality", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-plurality"), STEP_ROBOT_ELECTORATE="1000")  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        lane = self.lane_run()
        self.assertIn("ELECTORATE:1000", lane)
        self.assertIn("Electorate:1000", lane)
        self.assertEqual(lane[-1], "scripts/e2e/robot/plurality.robot")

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
                result = self.run_battery("--lanes", "plurality", "--skip-images", "--skip-build",
                                          STEP_E2E_PROJECT=self.project("battery-sampled-" + kills),
                                          STEP_E2E_OUTPUT_DIR=str(output), FAKE_DOCKER_MODE="sampled",
                                          FAKE_SAMPLES=samples + f"2000\twindmill\t100\t200\t{kills}\t9\n")  # fmt: skip
                self.assertEqual(result.returncode, code, result.stderr)
                arguments = (self.root / "sampler-args").read_text().split()
                self.assertEqual(arguments[0], str(output / "benchmarks/memory.tsv"))
                self.assertIn("harvest=", arguments)
                self.assertIn("windmill=id-windmill", arguments)
                others = arguments[arguments.index("--") + 1:]
                self.assertEqual(others, ["graphql-engine=id-graphql-engine", "beat=id-beat"])
                if code:
                    self.assertIn("for lack of memory since their containers started: windmill", result.stderr)
                    self.assertIn("plurality-oom", result.stderr)

    def test_strict_coverage_and_filters_reach_the_report(self):
        result = self.run_battery("--lanes", "core", "--skip-images", "--include", "family:ballot",
                                  STEP_E2E_PROJECT=self.project("battery-strict"), STEP_E2E_BATTERY_COVERAGE="strict")  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        lane = self.lane_run()
        self.assertIn("lane-coreANDfamily:ballot", lane)
        logged = self.python_log.read_text()
        self.assertIn("coverage --strict --require-lanes core", logged)
        # Neither pip nor Robot Framework's rebot: step-robot writes every report.
        self.assertFalse(any(line.startswith("-m ") for line in logged.splitlines()))

    def lane_runs(self):
        return [a for a in self.compose("run") if "--outputdir" in a]

    def test_the_credential_issuer_is_an_explicit_switch_that_defaults_to_none(self):
        issuer = str(self.root / ".devcontainer/docker-compose-robot-credential-issuer.yml")
        portal = str(self.root / ".devcontainer/docker-compose-robot-portal.yml")
        # Default: no issuer, and the cases that need one are left out.
        result = self.run_battery("--lanes", "stack", "--paths", "tally", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-no-issuer"))  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        (up,) = self.compose("up")
        self.assertNotIn(issuer, up)
        (lane,) = self.lane_runs()
        self.assertEqual(lane[lane.index("--exclude") + 1], "needs-credential-issuer")
        self.assertIn("STEP_E2E_CREDENTIAL_ISSUER=none", lane)
        # test: the overlay after the portal's, for start, lanes and teardown, and the other cases left out.
        self.log.unlink()
        result = self.run_battery("--lanes", "stack,browser", "--paths", "tally", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-issuer"), STEP_E2E_CREDENTIAL_ISSUER="test")  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        for call in self.compose("up") + self.compose("down") + self.lane_runs():
            files = [call[i + 1] for i, arg in enumerate(call) if arg == "-f"]
            self.assertEqual(files[-2:], [portal, issuer])
        for lane in self.lane_runs():
            self.assertEqual(lane[lane.index("--exclude") + 1], "needs-no-credential-issuer")
            self.assertIn("STEP_E2E_CREDENTIAL_ISSUER=test", lane)
        self.assertIn("Voter credential issuer: test", result.stdout)
        # The dry run leaves out the same cases.
        self.python_log.unlink()
        result = self.run_battery("--dry-run-only", "--lanes", "stack", STEP_E2E_CREDENTIAL_ISSUER="test")
        self.assertEqual(result.returncode, 0, result.stderr)
        (run,) = self.dry_runs()
        self.assertEqual(run[run.index("--exclude") + 1], "needs-no-credential-issuer")
        # Anything else is refused before Docker.
        self.log.unlink()
        result = self.run_battery("--lanes", "stack", STEP_E2E_CREDENTIAL_ISSUER="yes")
        self.assertEqual(result.returncode, 2)
        self.assertIn("STEP_E2E_CREDENTIAL_ISSUER must be none or test", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_every_lane_leaves_out_the_other_products_cases(self):
        # scripts/e2e/product names the product; every lane, dry or real, excludes the other's cases and
        # the driver reads the same product.
        result = self.run_battery("--lanes", "stack,browser", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-product"))  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        lanes = self.lane_runs()
        self.assertEqual(len(lanes), 2)
        for lane in lanes:
            excluded = [lane[i + 1] for i, arg in enumerate(lane) if arg == "--exclude"]
            self.assertIn("product:release-10.1", excluded)
            self.assertNotIn("product:ovcs", excluded)
            self.assertIn("STEP_E2E_PRODUCT=ovcs", lane)
        # STEP_E2E_PRODUCT overrides the file, for the dry run too.
        self.python_log.unlink()
        result = self.run_battery("--dry-run-only", "--lanes", "core,plurality", STEP_E2E_PRODUCT="release-10.1")
        self.assertEqual(result.returncode, 0, result.stderr)
        runs = self.dry_runs()
        self.assertEqual(len(runs), 2)
        for run in runs:
            excluded = [run[i + 1] for i, arg in enumerate(run) if arg == "--exclude"]
            self.assertIn("product:ovcs", excluded)
            self.assertNotIn("product:release-10.1", excluded)
        # An unknown product is refused before Docker.
        self.log.unlink()
        result = self.run_battery("--lanes", "stack", STEP_E2E_PRODUCT="10.1")
        self.assertEqual(result.returncode, 2)
        self.assertIn("must name ovcs or release-10.1", result.stderr)
        self.assertEqual(self.calls(), [])

    def test_a_kept_run_with_the_issuer_is_removed_with_its_overlays(self):
        issuer = str(self.root / ".devcontainer/docker-compose-robot-credential-issuer.yml")
        output = self.root / "kept output"
        result = self.run_battery("--lanes", "stack", "--keep", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-kept-issuer"), STEP_E2E_CREDENTIAL_ISSUER="test",
                                  STEP_E2E_OUTPUT_DIR=str(output))  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        (hint,) = [line for line in result.stdout.splitlines() if line.startswith("Retained ")]
        self.assertEqual(shlex.split(hint.split("with: ", 1)[1]),
                         [f"STEP_E2E_PROJECT={self.project('battery-kept-issuer')}", f"STEP_E2E_OUTPUT_DIR={output}",
                          "scripts/e2e/run-battery.sh", "--down"])  # fmt: skip
        result = self.run_battery("--down", STEP_E2E_PROJECT=self.project("battery-kept-issuer"), STEP_E2E_OUTPUT_DIR=str(output))
        self.assertEqual(result.returncode, 0, result.stderr)
        (down,) = self.compose("down")
        self.assertIn("--volumes", down)
        self.assertEqual(down[down.index(issuer) - 1], "-f")

    def test_the_portal_image_tag_isolates_developer_runs(self):
        result = self.run_battery("--lanes", "browser", "--skip-build", STEP_E2E_PROJECT=self.project("battery-tag"),
                                  STEP_E2E_IMAGE_TAG="mine")  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        (build,) = [b for b in self.compose("build") if "voting-portal" in b]
        self.assertEqual(build[-2:], ["voting-portal", "admin-portal"])
        self.assertEqual({c["tag"] for c in self.calls()}, {"mine"})
        portal = (ROOT / ".devcontainer/docker-compose-robot-portal.yml").read_text()
        for name in ("voting-portal", "admin-portal"):
            self.assertIn(f"image: step-backend-e2e-{name}:${{STEP_E2E_IMAGE_TAG:-local}}", portal)
        self.log.unlink()
        result = self.run_battery("--lanes", "browser", "--skip-build", STEP_E2E_PROJECT=self.project("battery-tree"),
                                  STEP_E2E_IMAGE_TAG="tree", FAKE_DOCKER_MODE="success")  # fmt: skip
        # The copied tree is no checkout: tree needs git, and fails before Docker.
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.compose("up"), [])

    def test_saved_images_split_the_stack_from_the_portals(self):
        archives = self.root / "images"
        result = self.run_battery("--lanes", "stack,browser", "--build-only", "--skip-build",
                                  "--save-images", str(archives), STEP_E2E_PROJECT=self.project("battery-save"))  # fmt: skip
        if result.returncode and "zstd" in result.stderr:
            lacking(self, "zstd")
        self.assertEqual(result.returncode, 0, result.stderr)
        saves = [c["args"] for c in self.calls() if c["args"][0] == "save"]
        self.assertEqual(saves[0][1:], ["runtime:local"])
        self.assertEqual(saves[1][1:], ["step-backend-e2e-admin-portal:local",
                                        "step-backend-e2e-voting-portal:local"])  # fmt: skip
        self.assertEqual(self.compose("up"), [])

    def test_the_harness_tools_run_the_named_step_robot_else_the_reused_one_else_a_cargo_build(self):
        bin_dir = self.root / ".cache/backend-e2e/bin"
        reused = bin_dir / "step-robot"
        reused.write_text(f'#!/bin/sh\necho "reused $*" >> "$FAKE_PYTHON_LOG"\nexec "{self.step_robot}" "$@"\n')
        reused.chmod(0o755)
        fake_cargo = self.root / "fakebin/cargo"
        # Like cargo, it builds into CARGO_TARGET_DIR (relative to packages/), else target.
        fake_cargo.write_text(
            '#!/bin/sh\necho "cargo $* in $(pwd) into ${CARGO_TARGET_DIR:-target}" >> "$FAKE_PYTHON_LOG"\n'
            'target=${CARGO_TARGET_DIR:-target}\n'
            'mkdir -p "$target/debug" && cp "$FAKE_STEP_ROBOT_SOURCE" "$target/debug/step-robot"\n'
        )  # fmt: skip
        fake_cargo.chmod(0o755)
        (self.root / "packages").mkdir()
        unnamed = {**self.env, "FAKE_STEP_ROBOT_SOURCE": str(self.step_robot)}
        unnamed.pop("STEP_E2E_STEP_ROBOT")

        def run(*args, **environment):
            self.python_log.unlink(missing_ok=True)
            result = subprocess.run([str(self.root / "scripts/e2e/run-battery.sh"), *args],
                                    env={**unnamed, **environment},
                                    capture_output=True, text=True, timeout=30, check=False)  # fmt: skip
            self.assertEqual(result.returncode, 0, result.stderr)
            return self.python_log.read_text()

        # --skip-build reuses STEP_E2E_BIN_DIR's step-robot when it runs here.
        logged = run("--dry-run-only", "--skip-build", "--lanes", "core")
        self.assertIn("reused product", logged)
        self.assertNotIn("cargo ", logged)
        # Otherwise this checkout's, built with cargo in packages/.
        logged = run("--dry-run-only", "--lanes", "core")
        self.assertIn(f"cargo build --locked --quiet -p step-robot in {self.root / 'packages'} into target", logged)
        self.assertNotIn("reused ", logged)
        self.assertIn("check-harness", logged)
        # Review round 5: the build honours CARGO_TARGET_DIR, absolute or relative to packages/,
        # and runs the step-robot it built there.
        for target, built in ((str(self.root / "elsewhere"), self.root / "elsewhere"),
                              ("relative", self.root / "packages/relative")):  # fmt: skip
            logged = run("--dry-run-only", "--lanes", "core", CARGO_TARGET_DIR=target)
            self.assertIn(f"into {target}", logged)
            self.assertTrue((built / "debug/step-robot").is_file(), built)
            self.assertIn("check-harness", logged)
        # A reused step-robot that cannot run here (another platform) is built instead.
        reused.write_text("#!/bin/sh\nexit 126\n")
        logged = run("--dry-run-only", "--skip-build", "--lanes", "core")
        self.assertIn("cargo build", logged)

    def test_the_test_credential_issuer_needs_step_robot_in_the_binaries(self):
        result = self.run_battery("--lanes", "browser", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-issuer-tool"),
                                  STEP_E2E_CREDENTIAL_ISSUER="test")  # fmt: skip
        self.assertEqual(result.returncode, 0, result.stderr)
        (self.root / ".cache/backend-e2e/bin/step-robot").unlink()
        self.log.unlink()
        result = self.run_battery("--lanes", "browser", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-issuer-tool"),
                                  STEP_E2E_CREDENTIAL_ISSUER="test")  # fmt: skip
        self.assertNotEqual(result.returncode, 0)
        missing = self.root / ".cache/backend-e2e/bin/step-robot"
        self.assertIn(f"Missing battery tool(s): {missing}", result.stderr)
        self.assertEqual(self.compose("up"), [])
        # Without the issuer the browser lane still needs it: step-robot runs the lane.
        result = self.run_battery("--lanes", "browser", "--skip-images", "--skip-build",
                                  STEP_E2E_PROJECT=self.project("battery-issuer-tool"))  # fmt: skip
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(f"Missing battery tool(s): {missing}", result.stderr)


class MissingTools(unittest.TestCase):
    """Review round 5: without a built step-robot the battery tests skipped, under CI too."""

    def test_a_missing_tool_skips_locally_and_fails_under_ci(self):
        from unittest.mock import patch

        case = BatteryRunSafety("test_saved_images_split_the_stack_from_the_portals")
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
    unittest.main()
