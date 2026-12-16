# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

import contextlib
import csv
import fcntl
import importlib.util
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

from scripts.e2e.journeys import fixtures

# Skipped without Robot Framework, except where STEP_E2E_REQUIRE_ROBOT makes its absence an error.
needs_robot = unittest.skipUnless(
    importlib.util.find_spec("robot") or os.environ.get("STEP_E2E_REQUIRE_ROBOT"),
    "needs Robot Framework on PYTHONPATH",
)
needs_docker = unittest.skipUnless(shutil.which("docker"), "needs docker compose to resolve the configuration")


class CouncilFixtureTests(unittest.TestCase):
    def test_candidate_area_and_contest_links(self):
        doc = fixtures.council_event("http://localhost:3000", "sample")
        (election,) = doc["elections"]
        (contest,) = doc["contests"]
        (area,) = doc["areas"]
        (link,) = doc["area_contests"]
        self.assertEqual(contest["election_id"], election["id"])
        self.assertEqual(
            (link["area_id"], link["contest_id"]), (area["id"], contest["id"])
        )
        self.assertEqual(area["name"], fixtures.AREA_NAME)
        candidates = doc["candidates"]
        self.assertEqual(
            [fixtures.display_name(c) for c in candidates], ["Alice", "Bob", "Carol"]
        )
        self.assertEqual(len({c["id"] for c in candidates}), 3)
        self.assertEqual({c["contest_id"] for c in candidates}, {contest["id"]})

    def test_census_enrolls_each_identity_once(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "voters.csv"
            users = fixtures.write_census(path, "sample", 1000, "council-sample")
            with path.open() as csv_file:
                records = list(csv.DictReader(csv_file))
        self.assertEqual(len(set(users)), 1000)
        self.assertEqual([record["username"] for record in records], users)
        self.assertEqual({r["area_name"] for r in records}, {fixtures.AREA_NAME})
        self.assertEqual(
            {r["authorized-election-ids"] for r in records}, {"council-sample"}
        )


WRITABLE_BINDS = {("driver", "/out"), ("b4v6", "/workspaces")}


class StackIsolationTests(unittest.TestCase):
    @needs_docker
    def test_services_own_their_data_and_publish_no_host_ports(self):
        status, services, directory = compose_config()
        self.assertEqual(status, 0)
        visited, pending = set(), run_sh_array("SERVICES") + ["driver"]
        while pending:
            name = pending.pop()
            if name in visited:
                continue
            visited.add(name)
            service = services[name]
            with self.subTest(service=name):
                self.assertFalse(service.get("ports"))
                self.assertFalse(service.get("container_name"))
                self.assertNotEqual(service.get("network_mode"), "host")
                for mount in service.get("volumes", []):
                    # The driver writes its results; docker-compose-ci.yml keeps the base file's
                    # writable checkout mount for b4v6 (reported, not changed by this harness).
                    if mount["type"] == "bind" and (name, mount["target"]) not in WRITABLE_BINDS:
                        self.assertTrue(mount.get("read_only"), mount["target"])
                    if mount["type"] == "volume":
                        self.assertFalse(mount["source"].startswith("/"))
            pending.extend(service.get("depends_on", {}))
        # Native trustees and B4; nothing of 10.1's B3, Braid board, immudb or RabbitMQ.
        self.assertTrue({"b4v6", "postgres-b4v6", "trustee1", "trustee2", "harvest", "windmill"} <= visited)
        self.assertFalse({"immudb", "immudb-init", "rabbitmq", "b3", "postgres-b3"} & set(services))


def compose_config(*overlays, environment=None, libraries=True):
    """(status, services, directory) as Compose resolves the backend E2E stack and the overlays."""
    with tempfile.TemporaryDirectory() as directory:
        copy = Path(directory) / ".devcontainer"
        copy.mkdir()
        for path in (fixtures.ROOT / ".devcontainer").glob("docker-compose*.yml"):
            shutil.copyfile(path, copy / path.name)
        shutil.copyfile(fixtures.ROOT / ".devcontainer/.env.development", copy / ".env.development")
        shutil.copyfile(fixtures.ROOT / ".devcontainer/.env.development", copy / ".env")
        env = {**os.environ, "STEP_E2E_BIN_DIR": directory, "STEP_E2E_OUTPUT_DIR": directory, **(environment or {})}
        env.pop("STEP_E2E_ROBOT_LIBRARIES", None)
        if libraries:
            env["STEP_E2E_ROBOT_LIBRARIES"] = directory
        files = [".devcontainer/docker-compose.yml", ".devcontainer/docker-compose-ci.yml", *overlays]
        result = subprocess.run(
            ["docker", "compose", "-p", "robot-image-test", "--env-file", ".devcontainer/.env.development",
             "--profile", "full", "--profile", "e2e", *[a for f in files for a in ("-f", f)],
             "config", "--format", "json"],
            cwd=directory, env=env, capture_output=True, check=False,
        )  # fmt: skip
        # The resolved configuration holds development credentials: never print it.
        services = json.loads(result.stdout)["services"] if result.returncode == 0 else None
        return result.returncode, services, directory


def compose_services(*overlays, environment=None):
    """Services as Compose resolves the backend E2E stack (docker-compose.yml, docker-compose-ci.yml)
    and the given overlays, from a copy of .devcontainer so a missing .env is never created here."""
    with tempfile.TemporaryDirectory() as directory:
        copy = Path(directory) / ".devcontainer"
        copy.mkdir()
        for path in (fixtures.ROOT / ".devcontainer").glob("docker-compose*.yml"):
            shutil.copyfile(path, copy / path.name)
        shutil.copyfile(fixtures.ROOT / ".devcontainer/.env.development", copy / ".env.development")
        shutil.copyfile(fixtures.ROOT / ".devcontainer/.env.development", copy / ".env")
        env = {**os.environ, "STEP_E2E_BIN_DIR": directory, "STEP_E2E_OUTPUT_DIR": directory,
               "STEP_E2E_ROBOT_LIBRARIES": directory, **(environment or {})}  # fmt: skip
        files = [".devcontainer/docker-compose.yml", ".devcontainer/docker-compose-ci.yml", *overlays]
        result = subprocess.run(
            ["docker", "compose", "-p", "robot-image-test", "--env-file", ".devcontainer/.env.development",
             "--profile", "full", "--profile", "e2e", *[a for f in files for a in ("-f", f)],
             "config", "--format", "json"],
            cwd=directory, env=env, capture_output=True, check=False,
        )  # fmt: skip
    # The resolved configuration holds development credentials: never print it.
    if result.returncode:
        raise AssertionError(f"docker compose config failed with status {result.returncode}")
    return json.loads(result.stdout)["services"]


class JwksCachePolicyTests(unittest.TestCase):
    """Signing-key freshness: Hasura re-reads the published realm keys when their Cache-Control
    expires, and refuses a fresh event realm's tokens (invalid-jwt) until then."""

    NAME = "AWS_S3_JWKS_CACHE_POLICY"

    def test_shipped_defaults_cache_the_key_document_for_one_second(self):
        for name in (".devcontainer/.env.development", ".devcontainer/.env.remote-deployment.example",
                     "scripts/airgap-files/.env"):  # fmt: skip
            values = []
            for line in (fixtures.ROOT / name).read_text().splitlines():
                line = line.strip()
                if line.startswith(self.NAME + "="):
                    values.append(line.split("=", 1)[1].strip().strip("\"'"))
            self.assertEqual(values, ["max-age=1"], name)

    def test_standalone_guide_uploads_certs_with_one_second_policy(self):
        guide = "docs/docusaurus/docs/10-try_it_out/01-full-standalone-deployment/01-full-standalone-deployment.md"
        uploads = [line.strip() for line in (fixtures.ROOT / guide).read_text().splitlines()
                   if "mc cp" in line and "certs.json" in line and "Cache-Control" in line]  # fmt: skip
        self.assertTrue(uploads, guide)
        for line in uploads:
            self.assertIn("--attr Cache-Control=max-age=1 ", line, guide)

    @unittest.skipUnless(shutil.which("docker"), "needs docker compose to resolve the configuration")
    def test_windmill_and_the_driver_receive_the_operator_policy(self):
        services = compose_services(environment={self.NAME: "max-age=7"})
        self.assertEqual(services["windmill"]["environment"][self.NAME], "max-age=7")
        self.assertEqual(services["driver"]["environment"][self.NAME], "max-age=7")

    @unittest.skipUnless(shutil.which("docker"), "needs docker compose to resolve the configuration")
    def test_the_stack_publishes_with_the_shipped_policy_by_default(self):
        with mock.patch.dict(os.environ):
            os.environ.pop(self.NAME, None)
            services = compose_services()
        self.assertEqual(services["windmill"]["environment"][self.NAME], "max-age=1")


def run_sh_array(name):
    import re

    text = (fixtures.ROOT / "scripts/e2e/run.sh").read_text()
    return re.search(rf"^{name}=\(([^)]*)\)", text, re.MULTILINE).group(1).split()


IMAGE_GRAPH = {
    "init": {"image": "alpine"},
    "db": {"image": "robot-db:t", "build": {"context": "db"}, "depends_on": {"init": {}}},
    "db-keys": {"image": "robot-db:t", "depends_on": {"init": {}}},
    "api": {"image": "robot-runtime:t", "build": {"context": "."}, "depends_on": {"db": {}, "queue": {}}},
    "worker": {"image": "robot-runtime:t", "depends_on": {"api": {}}},
    "queue": {"image": "rabbitmq:3"},
    "unused": {"image": "robot-unused:t", "build": {"context": "u"}},
}


class ImagePlanTests(unittest.TestCase):
    """Shards start with --no-build --pull never: every image of the started closure is loaded or pulled."""

    def setUp(self):
        from scripts.e2e import image_plan

        self.image_plan = image_plan

    def check_complete(self, services, result):
        images = {services[name]["image"] for name in result["started"]}
        self.assertEqual(images - set(result["saved"]) - set(result["pulled"].values()), set())
        self.assertFalse(set(result["pulled"].values()) & set(result["saved"]))

    def test_dependencies_outside_the_list_are_planned_and_reused_images_never_pulled(self):
        result = self.image_plan.plan(IMAGE_GRAPH, ["worker", "db-keys"])
        self.assertEqual(sorted(result["started"]), ["api", "db", "db-keys", "init", "queue", "worker"])
        self.assertEqual(result["pulled"], {"init": "alpine", "queue": "rabbitmq:3"})
        self.assertEqual(result["reused"], {"db-keys": "robot-db:t", "worker": "robot-runtime:t"})
        self.assertEqual(result["saved"], ["robot-db:t", "robot-runtime:t"])
        self.assertEqual(sorted(result["buildable"]), ["api", "db"])
        self.check_complete(IMAGE_GRAPH, result)
        with self.assertRaises(KeyError):
            self.image_plan.plan(IMAGE_GRAPH, ["missing"])

    def test_the_command_line_prints_one_item_per_line_and_nothing_when_empty(self):
        graph = json.dumps({"services": IMAGE_GRAPH})
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.image_plan.main(["pulled", "worker"], io.StringIO(graph))
        self.assertEqual(out.getvalue().splitlines(), ["init", "queue"])
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.image_plan.main(["pulled", "db-keys", "db"], io.StringIO(graph))
        self.assertEqual(out.getvalue(), "init\n")
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.image_plan.main(["plan", "worker"], io.StringIO(graph))
        self.assertIn("Pulled: init (alpine), queue (rabbitmq:3)", out.getvalue())

    @unittest.skipUnless(shutil.which("docker"), "needs docker compose to resolve the configuration")
    @needs_docker
    def test_each_shard_plan_from_the_resolved_configuration(self):
        from scripts.e2e import selection

        overlay = ".devcontainer/docker-compose-robot-portal.yml"
        base, full = compose_config()[1], compose_config(overlay)[1]
        listed = run_sh_array("SERVICES") + ["driver"]
        stack = self.image_plan.plan(base, listed)
        self.assertNotIn("monitoring-renderer", stack["pulled"])
        portals = {full[n]["image"] for n in ("voting-portal", "admin-portal")}
        for row in selection.plan_shards():
            lanes = row["lanes"].split(",")
            with self.subTest(shard=row["shard"]):
                services = full if "browser" in lanes else base
                requested = listed + (sorted(set(full) - set(base)) if "browser" in lanes else [])
                result = self.image_plan.plan(services, requested)
                self.assertEqual(result["pulled"].get("postgres-volume-init"), "alpine")
                self.assertFalse(set(result["pulled"]) & set(result["reused"]))
                self.assertIn("driver", result["reused"])
                self.check_complete(services, result)
                self.assertLessEqual(set(stack["saved"]), set(result["saved"]))
                self.assertEqual(set(result["saved"]) - set(stack["saved"]), portals if "browser" in lanes else set())


class TransientRetryTests(unittest.TestCase):
    def setUp(self):
        from scripts.e2e import transient_retry

        self.retry = transient_retry

    def test_rate_limits_server_errors_and_resets_are_transient(self):
        for output in (
            "[ERROR] Non-resolvable parent POM: Could not transfer artifact org.keycloak:keycloak-parent:pom:26.5.5"
            " from/to central (https://repo.maven.apache.org/maven2): status code: 429, reason phrase:"
            " Too Many Requests (429)",
            "Error response from daemon: toomanyrequests: You have reached your pull rate limit.",
            "error: failed to fetch https://registry.yarnpkg.com/x: 503 Service Unavailable",
            "ERROR: failed to solve: read tcp 10.1.0.4:443: connection reset by peer",
            "E: Failed to fetch http://deb.debian.org/debian/pool/x.deb  Connection timed out",
        ):
            self.assertEqual(self.retry.classify(output)[0], "transient", output)

    def test_missing_artifacts_refused_logins_and_compile_errors_fail_at_once(self):
        for output in (
            "[ERROR] Failed to execute goal: Could not find artifact org.example:missing:jar:1.0 in central"
            " (https://repo.maven.apache.org/maven2), status code: 404",
            "[ERROR] COMPILATION ERROR : Foo.java:[12,5] cannot find symbol",
            "Error response from daemon: pull access denied for step-backend-e2e-cargo-packages, repository does not exist",
            "error[E0425]: cannot find value `x` in this scope",
            "Error: unauthorized: authentication required",
            "ERROR: failed to solve: process did not complete successfully: exit code: 1",
        ):
            self.assertEqual(self.retry.classify(output)[0], "permanent", output)
        self.assertEqual(self.retry.classify("#12 0.4 429 files copied\nexit code: 2")[0], "permanent")

    def test_retries_are_bounded_and_only_follow_transient_failures(self):
        def runner(results):
            calls = []

            def once(command):
                calls.append(command)
                return results[len(calls) - 1]

            return calls, once

        slept = []
        with contextlib.redirect_stderr(io.StringIO()) as log:
            calls, once = runner([(1, "ERROR: status code: 429"), (0, "")])
            self.assertEqual(self.retry.run(["build"], 3, [30, 90], slept.append, once), 0)
            self.assertEqual((len(calls), slept), (2, [30]))
            calls, once = runner([(1, "ERROR: 503 Service Unavailable")] * 3)
            self.assertEqual(self.retry.run(["build"], 3, [30, 90], slept.append, once), 1)
            self.assertEqual((len(calls), slept), (3, [30, 30, 90]))
            calls, once = runner([(2, "[ERROR] Could not find artifact x, status code: 404")])
            self.assertEqual(self.retry.run(["build"], 3, [30, 90], slept.append, once), 2)
            self.assertEqual(len(calls), 1)
        self.assertIn("Attempt 1 of 3 failed with a transient error", log.getvalue())
        self.assertIn("Attempt 3 of 3 failed", log.getvalue())
        self.assertIn("not a transient error, not retried", log.getvalue())

    REGISTRY_TIMEOUT = (
        'Error response from daemon: Get "https://auth.docker.io/token?scope=repository%3Alibrary%2Fpostgres'
        '%3Apull&service=registry.docker.io": context deadline exceeded (Client.Timeout exceeded while awaiting'
        " headers)"
    )

    def test_a_registry_request_that_timed_out_is_transient(self):
        for output in (
            self.REGISTRY_TIMEOUT,
            'Error response from daemon: Get "https://registry-1.docker.io/v2/": net/http: request canceled while'
            " waiting for connection (Client.Timeout exceeded while awaiting headers)",
            'failed to resolve reference "docker.io/library/rabbitmq:3": failed to do request: Head'
            ' "https://registry-1.docker.io/v2/library/rabbitmq/manifests/3": context deadline exceeded',
            'Error response from daemon: Get "https://registry-1.docker.io/v2/": net/http: TLS handshake timeout',
            "Error: dial tcp 54.1.2.3:443: i/o timeout",
        ):
            self.assertEqual(self.retry.classify(output)[0], "transient", output)

    CANCELED = (
        'Error response from daemon: Get "https://registry-1.docker.io/v2/": net/http: request canceled'
        " (Client.Timeout exceeded while awaiting headers)"
    )
    CANCELED_TOKEN = (
        'Error response from daemon: Get "https://auth.docker.io/token?scope=repository%3Alibrary%2Frabbitmq'
        '%3Apull&service=registry.docker.io": net/http: request canceled (Client.Timeout exceeded while'
        " awaiting headers)"
    )

    def test_a_request_canceled_without_a_deadline_is_transient_unless_a_permanent_failure_is_beside_it(self):
        for output in (self.CANCELED, self.CANCELED_TOKEN, f" ✘ rabbitmq Error {self.CANCELED[27:]}"):
            self.assertEqual(self.retry.classify(output), ("transient", "request timed out"), output)
        for permanent in ("Error response from daemon: pull access denied for robot/missing",
                          "Error: unauthorized: incorrect username or password"):  # fmt: skip
            self.assertEqual(self.retry.classify(f"{self.CANCELED}\n{permanent}")[0], "permanent")
        for unnamed in ("Error: net/http: request canceled (Client.Timeout exceeded while awaiting headers)",
                        'Error response from daemon: Get "https://registry-1.docker.io/v2/":\n'
                        "Error: net/http: request canceled (Client.Timeout exceeded while awaiting headers)"):  # fmt: skip
            self.assertEqual(self.retry.classify(unnamed), ("permanent", "no transient network signature"))

    def test_a_full_disk_beside_a_registry_timeout_is_never_retried(self):
        for full in ("Error response from daemon: write /var/lib/docker/tmp/x: no space left on device",
                     "ERROR: failed to solve: failed to copy: write /var/lib/buildkit/x: no space left on device",
                     "Error: ENOSPC: write /tmp/step-e2e-core/x"):  # fmt: skip
            self.assertEqual(self.retry.classify(full)[0], "permanent", full)
            self.assertEqual(self.retry.classify(f"{self.REGISTRY_TIMEOUT}\n{full}")[0], "permanent", full)

    def test_the_last_error_is_printed_without_credentials_query_or_colour(self):
        line = (
            "\x1b[31mError response from daemon: Get \"https://robot:SyntheticPull9@registry.example.invalid/v2/"
            '?probe=QueryValue77&service=x": ' + f"token {SYNTHETIC_JWT} context deadline exceeded\x1b[0m"
        )
        with mock.patch.dict(os.environ, {"ROBOT_PROBE_PASSWORD": "SyntheticPull9"}):
            printed = self.retry.last_error("Pulling\n" + line + "\n")
        self.assertTrue(printed.startswith('Error response from daemon: Get "https://registry.example.invalid/v2/'))
        for fragment in ("\x1b", "robot:", "SyntheticPull9", "QueryValue77", "probe="):
            self.assertNotIn(fragment, printed)
        self.assertIn("<redacted token>", printed)
        self.assertLessEqual(len(self.retry.last_error("Error " + "x" * 5000)), 300)
        self.assertEqual(self.retry.last_error("Error " + SYNTHETIC_JWT + " " + "y" * 400)[:24], "Error <redacted token> y")

    def test_a_pathological_line_is_classified_quickly_and_a_real_line_is_unaffected(self):
        started = time.monotonic()
        verdict = self.retry.classify("Error " + 'get "http://x": ' * 12500 + " context deadline exceeded")
        self.assertLess(time.monotonic() - started, 0.5)
        self.assertEqual(verdict, ("permanent", "no transient network signature"))
        self.assertEqual(self.retry.classify(self.REGISTRY_TIMEOUT), ("transient", "request timed out"))
        self.assertEqual(self.retry.classify(self.CANCELED_TOKEN), ("transient", "request timed out"))

    def test_a_malformed_url_in_the_last_error_still_returns_the_command_status(self):
        malformed = 'Error response from daemon: Get "http://[bad/v2/?probe=QueryValue77": context deadline exceeded'
        self.assertEqual(self.retry.printable(malformed),
                         'Error response from daemon: Get "http://<unreadable URL>": context deadline exceeded')  # fmt: skip
        with mock.patch.object(self.retry.diagnostics, "redact", side_effect=RuntimeError("probe")):
            self.assertEqual(self.retry.printable("Error: anything"), "<line not printable>")
        calls = []

        def once(command):
            calls.append(command)
            return 18, malformed + "\n"

        with contextlib.redirect_stderr(io.StringIO()) as log:
            self.assertEqual(self.retry.run(["docker", "compose", "pull"], 2, [30], lambda delay: None, once), 18)
        self.assertEqual(len(calls), 2)
        self.assertIn("no attempts left. Last error: Error response from daemon: Get \"http://<unreadable URL>\"",
                      log.getvalue())  # fmt: skip
        self.assertNotIn("[bad", log.getvalue())
        self.assertNotIn("QueryValue77", log.getvalue())
        self.assertNotIn("Traceback", log.getvalue())

    def test_the_helper_runs_as_a_file_from_anywhere_and_as_a_module(self):
        environment = {k: v for k, v in os.environ.items() if k != "PYTHONPATH"}
        script = fixtures.ROOT / "scripts/e2e/transient_retry.py"
        with tempfile.TemporaryDirectory() as elsewhere:
            forms = (
                ([sys.executable, "scripts/e2e/transient_retry.py"], fixtures.ROOT),
                ([sys.executable, str(script)], elsewhere),
                ([sys.executable, "-m", "scripts.e2e.transient_retry"], fixtures.ROOT),
            )
            for form, cwd in forms:
                for command, status in ((["/usr/bin/true"], 0), (["/bin/sh", "-c", "exit 7"], 7)):
                    result = subprocess.run([*form, "--attempts", "1", "--delays", "0", "--", *command], cwd=cwd,
                                            env=environment, capture_output=True, text=True, check=False)  # fmt: skip
                    self.assertEqual(result.returncode, status, (form, cwd, result.stderr))
                    self.assertNotIn("Traceback", result.stderr)
            printed = (
                'echo \'Error response from daemon: Get "https://robot:SyntheticPull9@registry.example.invalid/v2/'
                f'?probe=QueryValue77": token {SYNTHETIC_JWT} context deadline exceeded\'; exit 18'
            )
            result = subprocess.run([sys.executable, str(script), "--attempts", "2", "--delays", "0", "--",
                                     "/bin/sh", "-c", printed], cwd=elsewhere, env=environment,
                                    capture_output=True, text=True, check=False)  # fmt: skip
        self.assertEqual(result.returncode, 18, result.stderr)
        self.assertIn('Last error: Error response from daemon: Get "https://registry.example.invalid/v2/": token'
                      " <redacted token>", result.stderr)  # fmt: skip
        for fragment in ("SyntheticPull9", "QueryValue77", SYNTHETIC_JWT.split(".")[2], "Traceback"):
            self.assertNotIn(fragment, result.stderr)

    def test_a_server_error_then_a_canceled_request_then_success_returns_success(self):
        results = iter([
            (18, "Error response from daemon: received unexpected HTTP status: 500 Internal Server Error"),
            (18, self.CANCELED_TOKEN),
            (0, "Pulled"),
        ])  # fmt: skip
        calls, slept = [], []

        def once(command):
            calls.append(command)
            return next(results)

        with contextlib.redirect_stderr(io.StringIO()) as log:
            self.assertEqual(self.retry.run(["docker", "compose", "pull"], 3, [30, 90], slept.append, once), 0)
        self.assertEqual((len(calls), slept), (3, [30, 90]))
        self.assertIn("Attempt 1 of 3 failed with a transient error (500)", log.getvalue())
        self.assertIn("Attempt 2 of 3 failed with a transient error (request timed out)", log.getvalue())

    def test_a_timeout_beside_a_permanent_failure_or_without_a_request_is_permanent(self):
        for output in (
            "Error response from daemon: pull access denied for robot/missing, repository does not exist",
            'Error response from daemon: Get "https://registry-1.docker.io/v2/": unauthorized: incorrect username'
            " or password",
            "Error response from daemon: denied: requested access to the resource is denied",
            "Error response from daemon: manifest for postgres:99.robot not found: manifest unknown",
            "Error response from daemon: Head \"https://registry.example.invalid/v2/x\": 403 Forbidden",
            "ERROR: failed to solve: process did not complete successfully: exit code: 1",
            "service \"robot\" refers to undefined volume data: invalid compose project",
            self.REGISTRY_TIMEOUT + "\nError response from daemon: pull access denied for robot/missing",
            self.REGISTRY_TIMEOUT + "\nError: unauthorized: authentication required",
        ):
            self.assertEqual(self.retry.classify(output)[0], "permanent", output)
        self.assertEqual(self.retry.classify("Error: health check failed: context deadline exceeded"),
                         ("permanent", "no transient network signature"))  # fmt: skip

    def test_a_registry_timeout_is_retried_to_the_bound_and_then_fails_with_its_last_error(self):
        calls, slept = [], []

        def once(command):
            calls.append(command)
            return 18, f"Pulling postgres\n{self.REGISTRY_TIMEOUT}\n"

        with contextlib.redirect_stderr(io.StringIO()) as log:
            self.assertEqual(self.retry.run(["docker", "compose", "pull"], 3, [30, 90], slept.append, once), 18)
        self.assertEqual((len(calls), slept), (3, [30, 90]))
        self.assertIn("Attempt 3 of 3 failed (request timed out); no attempts left. Last error: Error response"
                      ' from daemon: Get "https://auth.docker.io/token', log.getvalue())  # fmt: skip
        calls.clear()
        with contextlib.redirect_stderr(io.StringIO()) as log:
            def once_denied(command):
                calls.append(command)
                return 1, "Error: pull access denied for robot/x"

            self.assertEqual(self.retry.run(["docker", "compose", "pull"], 3, [30, 90], slept.append, once_denied), 1)
        self.assertEqual(len(calls), 1)

    def test_a_seeded_jitter_spreads_shards_and_always_waits_the_same(self):
        delays = [30, 90, 180, 300]
        shards = ("core-plurality", "stack-event", "stack-election-access-ballot", "stack-tally",
                  "browser-admin-event", "browser-portal-layout", "browser-portal-voter")  # fmt: skip
        waits = {shard: self.retry.jittered(delays, 60, shard) for shard in shards}
        for shard, wait in waits.items():
            extra = wait[0] - 30
            self.assertTrue(0 <= extra <= 60)
            self.assertEqual(wait, [delay + extra for delay in delays])
            self.assertEqual(self.retry.jittered(delays, 60, shard), wait)
        self.assertGreater(len({wait[0] for wait in waits.values()}), 1)
        self.assertEqual(self.retry.jittered(delays, 0, "any"), delays)

    def test_the_pull_takes_its_own_bound_and_jitter_while_builds_keep_the_defaults(self):
        seen = []

        def record(command, attempts, delays):
            seen.append((attempts, delays))
            return 0

        with mock.patch.object(self.retry, "run", side_effect=record):
            self.retry.main(["--attempts", "5", "--delays", "30,90,180,300", "--jitter", "60",
                             "--jitter-seed", "stack-tally", "--", "true"])  # fmt: skip
            self.retry.main(["--", "true"])
        self.assertEqual(seen[0], (5, self.retry.jittered([30, 90, 180, 300], 60, "stack-tally")))
        self.assertEqual(seen[1], (3, [30, 90]))
        with contextlib.redirect_stderr(io.StringIO()):
            for arguments in (["--jitter", "121", "--jitter-seed", "x", "--", "true"],
                              ["--jitter", "10", "--", "true"],
                              ["--delays", "600", "--jitter", "10", "--jitter-seed", "x", "--", "true"],
                              ["--attempts", "6", "--", "true"]):  # fmt: skip
                with self.assertRaises(SystemExit):
                    self.retry.main(arguments)
        script = (fixtures.ROOT / "scripts/e2e/run-battery.sh").read_text()
        workflow = (fixtures.ROOT / ".github/workflows/robot-election.yml").read_text()
        # Only image pulls go through the retry helper; builds and Robot never do.
        self.assertIn('then pulling --quiet "${pulled[@]}"', script)
        self.assertEqual(script.count("scripts.e2e.transient_retry"), 1)
        self.assertNotIn("transient_retry", script[script.index("robot_in() {"):])
        battery = workflow[workflow.index("\n  battery:\n"):workflow.index("\n  coverage:\n")]
        for line in ('STEP_E2E_PULL_ATTEMPTS: "5"', 'STEP_E2E_PULL_DELAYS: "30,90,180,300"',
                     'STEP_E2E_PULL_JITTER: "60"', "STEP_E2E_PULL_JITTER_SEED: ${{ matrix.shard }}"):  # fmt: skip
            self.assertIn(line, battery)
        self.assertNotIn("STEP_E2E_FETCH_", workflow)
        self.assertEqual(workflow.count("STEP_E2E_PULL_ATTEMPTS"), 1)

    def test_the_command_line_bounds_attempts_and_delays(self):
        with contextlib.redirect_stderr(io.StringIO()):
            for arguments in (["--attempts", "9", "--", "true"], ["--delays", "9999", "--", "true"], []):
                with self.assertRaises(SystemExit):
                    self.retry.main(arguments)
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(self.retry.main(["--", "true"]), 0)
            self.assertEqual(self.retry.main(["--attempts", "1", "--", "false"]), 1)


class BatterySettingsTests(unittest.TestCase):
    def setUp(self):
        from scripts.e2e.robot.battery.common import settings

        self.settings = settings

    def test_case_values_are_json_when_they_parse(self):
        literal = self.settings.literal
        self.assertEqual(literal("2"), 2)
        self.assertIs(literal("true"), True)
        self.assertIsNone(literal("null"))
        self.assertEqual(literal('"2"'), "2")
        self.assertEqual(literal("no-grace-period"), "no-grace-period")

    def test_paths_reach_lists_named_items_and_embedded_json(self):
        doc = fixtures.council_event("http://localhost:3000", "paths")
        event = doc["election_event"]
        settings = self.settings
        self.assertEqual(settings.read(event, "presentation.results_website.status"), "disabled")
        settings.write(event, "presentation.results_website.status", "enabled")
        self.assertIsInstance(event["presentation"]["results_website"], str)
        self.assertEqual(settings.read(event, "presentation.results_website.status"), "enabled")
        bob = settings.read(doc, "candidates[Bob]")
        self.assertEqual(fixtures.display_name(bob), "Bob")
        self.assertEqual(settings.read(doc, "contests.0.max_votes"), 1)
        self.assertIs(settings.read(doc, "contests.5.max_votes"), settings.MISSING)
        settings.write(doc, "elections.0.presentation.grace_period_secs", settings.MISSING)
        self.assertNotIn("grace_period_secs", doc["elections"][0]["presentation"])

    def test_writing_below_a_null_creates_the_object(self):
        item = {"presentation": None}
        self.settings.write(item, "presentation.voting_period_end", "allowed")
        self.assertEqual(item, {"presentation": {"voting_period_end": "allowed"}})


class BackgroundSeedTests(unittest.TestCase):
    def setUp(self):
        from scripts.e2e import background_seed

        self.seed = background_seed

    def test_an_explicit_seed_wins_over_the_environment_and_the_default(self):
        environment = {"STEP_ROBOT_BACKGROUND_SEED": "41"}
        self.assertEqual(self.seed.resolve("7", environment), (7, "flag"))
        self.assertEqual(self.seed.resolve(None, environment), (41, "environment"))
        self.assertEqual(self.seed.resolve(None, {"STEP_ROBOT_BACKGROUND_SEED": ""}), (1, "default"))
        self.assertEqual(self.seed.resolve(None, {}), (1, "default"))
        for wrong in ("-3", "seven", "1.5"):
            with self.assertRaises(ValueError):
                self.seed.resolve(wrong, {})

    def test_the_seed_is_recorded_with_one_line_replays_of_both_background_suites(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "background-seed.json"
            with mock.patch.dict(os.environ, {"STEP_ROBOT_BACKGROUND_SEED": "24751"}):
                with contextlib.redirect_stdout(io.StringIO()) as printed:
                    self.assertEqual(self.seed.main(["--record", str(path)]), 0)
            recorded = json.loads(path.read_text())
        self.assertEqual(printed.getvalue(), "24751 environment\n")
        self.assertEqual((recorded["seed"], recorded["source"]), (24751, "environment"))
        self.assertIn("--lanes core --paths ballot --seed 24751 --include family:ballot-background",
                      recorded["replay"]["core"])  # fmt: skip
        self.assertIn('--lanes stack --paths tally --seed 24751 --test "A seeded background',
                      recorded["replay"]["stack"])  # fmt: skip
        self.assertTrue(all("\n" not in command for command in recorded["replay"].values()))
        self.assertTrue(all(command.startswith("scripts/e2e/run-battery.sh ")
                            for command in recorded["replay"].values()))  # fmt: skip

    def test_the_replayed_suites_exist_where_the_shards_run_them(self):
        battery = fixtures.ROOT / "scripts/e2e/robot/battery"
        stack = (battery / "tally/background_stack.robot").read_text()
        self.assertIn(f"\n{self.seed.STACK_CASE}\n", stack)
        self.assertIn("lane-stack", stack)
        self.assertIn("${BACKGROUND_SEED}", stack)
        core = (battery / "ballot/ballot-backgrounds.robot").read_text()
        self.assertIn("lane-core    family:ballot-background", core)
        self.assertIn("${BACKGROUND_SEED}", core)
        from scripts.e2e import selection

        self.assertIn(
            {"shard": "stack-tally", "lanes": "stack", "paths": ["tally"], "credential_issuer": "test"},
            selection.plan_shards(),
        )
        cores = [row for row in selection.plan_shards() if row["lanes"] == "core"]
        self.assertEqual([row["paths"] for row in cores], [[]])

    def test_pull_requests_use_a_fixed_seed_and_other_runs_record_theirs(self):
        workflow = (fixtures.ROOT / ".github/workflows/robot-election.yml").read_text()
        self.assertIn("STEP_ROBOT_BACKGROUND_SEED: ${{ github.event_name == 'pull_request' && '1' "
                      "|| inputs.background_seed || github.run_id }}", workflow)  # fmt: skip
        self.assertIn("for file in bootstrap.json background-seed.json services.txt; do", workflow)
        self.assertIn('cat "$seed_file"', workflow)
        runner = (fixtures.ROOT / "scripts/e2e/run-battery.sh").read_text()
        self.assertIn('--variable "BACKGROUND_SEED:$background_seed" --metadata "Background seed:$background_seed"',
                      runner)  # fmt: skip
        self.assertIn('--record "$OUTPUT/background-seed.json"', runner)


class EmptySelectionTests(unittest.TestCase):
    def run_check(self, counts, *filters):
        from scripts.e2e import selection

        with tempfile.TemporaryDirectory() as directory:
            outputs = []
            for lane, count in counts.items():
                path = Path(directory) / f"{lane}.xml"
                path.write_text(f'<robot><statistics><total><stat pass="{count}" fail="0" skip="0">All Tests'
                                "</stat></total></statistics></robot>")  # fmt: skip
                outputs.append(str(path))
            target = str(fixtures.ROOT / "scripts/e2e/robot/plurality.robot")
            with contextlib.redirect_stderr(io.StringIO()) as printed:
                status = selection.main([*filters, "--target", target, *outputs])
        return status, printed.getvalue()

    def test_a_mistyped_case_name_fails_with_the_filter_and_the_closest_names(self):
        status, printed = self.run_check({"core": 0, "plurality": 0}, "--test", "Five ballots elect to council members")
        self.assertEqual(status, 1)
        self.assertIn("--test 'Five ballots elect to council members' selected no case in any lane", printed)
        self.assertIn("spelling and the shell quoting", printed)
        if importlib.util.find_spec("robot"):
            self.assertIn("'Five ballots elect two council members'", printed)

    def test_a_filter_that_selects_a_case_in_one_lane_passes(self):
        self.assertEqual(self.run_check({"core": 0, "plurality": 1}, "--include", "smoke")[0], 0)

    def test_an_unfiltered_check_without_require_is_unchanged(self):
        self.assertEqual(self.run_check({"core": 0, "stack": 0}), (0, ""))

    def test_the_plurality_output_must_record_the_expected_electorate(self):
        from scripts.e2e import selection

        with tempfile.TemporaryDirectory() as directory:
            def output(name, electorate, cases=1):
                path = Path(directory) / name
                path.write_text(f'<robot><suite name="Plurality"><meta name="Electorate">{electorate}</meta></suite>'
                                f'<statistics><total><stat pass="{cases}" fail="0" skip="0">All Tests</stat>'
                                "</total></statistics></robot>")  # fmt: skip
                return str(path)

            with contextlib.redirect_stderr(io.StringIO()) as printed:
                self.assertEqual(selection.main(["--require", "--electorate", "1000", output("a.xml", 1000)]), 0)
                self.assertEqual(selection.main(["--require", "--electorate", "1000", output("b.xml", 5)]), 1)
                self.assertEqual(selection.main(["--require", "--electorate", "1000", output("c.xml", 1000, 0)]), 1)
                self.assertEqual(selection.main(["--require", "--electorate", "1000"]), 1)
        self.assertIn("electorate 1000", printed.getvalue())

    def test_a_required_selection_fails_without_cases_and_names_the_selection(self):
        status, printed = self.run_check({"stack": 0}, "--require", "--lanes", "stack", "--paths", "portal")
        self.assertEqual(status, 1)
        self.assertIn("--lanes stack --paths portal selected no case in any lane", printed)
        self.assertEqual(self.run_check({}, "--require")[0], 1)
        self.assertEqual(self.run_check({"stack": 2}, "--require", "--lanes", "stack")[0], 0)


@needs_robot
class ShardSelectionTests(unittest.TestCase):
    """The plan job's selection: each shard runs the request's intersection with it, and a shard
    whose intersection selects no case is left out, read with Robot's own filters."""

    PLAN = {"shards": [
        {"shard": "core", "lanes": "core", "paths": []},
        {"shard": "plurality", "lanes": "plurality", "paths": [], "electorate": 1000},
        {"shard": "stack-ballot", "lanes": "stack", "paths": ["ballot"]},
        {"shard": "stack-tally", "lanes": "stack", "paths": ["tally"], "credential_issuer": "test"},
        {"shard": "browser-admin-event", "lanes": "browser", "paths": ["admin", "event"]},
        {"shard": "browser-portal-voter", "lanes": "browser", "paths": ["portal/a.robot", "portal/b.robot"],
         "credential_issuer": "test"},
    ]}  # fmt: skip
    SUITES = {
        "ballot/rules.robot": [("Ballot rule", "lane-core"), ("Ballot stack", "lane-stack")],
        "tally/count.robot": [("Tally count", "lane-core"), ("Tally stack", "lane-stack"),
                              ("Tally issuer", "lane-stack    needs-credential-issuer")],
        "admin/form.robot": [("Admin form", "lane-browser    pr"), ("Admin nightly", "lane-browser")],
        "event/branding.robot": [("Event branding", "lane-browser")],
        "portal/a.robot": [("Portal A", "lane-browser    pr    needs-credential-issuer")],
        "portal/b.robot": [("Portal B", "lane-browser"), ("Portal no issuer", "lane-browser    needs-no-credential-issuer")],
    }  # fmt: skip

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        for name, cases in self.SUITES.items():
            path = self.root / "battery" / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("*** Test Cases ***\n" + "".join(f"{case}\n    [Tags]    {tags}\n    No Operation\n"
                                                             for case, tags in cases))  # fmt: skip
        (self.root / "plurality.robot").write_text("*** Test Cases ***\nPlurality\n    No Operation\n")
        (self.root / "battery-shards.json").write_text(json.dumps(self.PLAN))

    def pick(self, *arguments):
        from scripts.e2e import selection

        output = self.root / "github-output"
        output.unlink(missing_ok=True)
        with contextlib.redirect_stdout(io.StringIO()) as out, contextlib.redirect_stderr(io.StringIO()) as err:
            status = selection.main(["--plan", str(self.root / "battery-shards.json"), "--github-output", str(output),
                                     "--battery", str(self.root / "battery"),
                                     "--plurality", str(self.root / "plurality.robot"), *arguments])  # fmt: skip
        written = output.read_text() if output.exists() else ""
        self.written = dict(line.split("=", 1) for line in written.splitlines())
        self.printed = err.getvalue()
        return status, out.getvalue().splitlines()

    def test_a_shard_whose_only_cases_belong_to_the_other_product_is_left_out(self):
        suite = self.root / "battery/event/branding.robot"
        suite.write_text(suite.read_text().replace("lane-browser", "lane-browser    product:release-10.1"))
        for product, expected in (("ovcs", False), ("release-10.1", True)):
            with self.subTest(product=product), mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": product}):
                status, shards = self.pick("--paths", "event")
                self.assertEqual(status, 0 if expected else 1, self.printed)
                self.assertEqual(shards, ["browser-admin-event browser event"] if expected else [])

    def test_no_filter_selects_every_shard_as_planned(self):
        status, shards = self.pick()
        self.assertEqual(status, 0, self.printed)
        self.assertEqual(shards, ["core core -", "plurality plurality -", "stack-ballot stack ballot",
                                  "stack-tally stack tally", "browser-admin-event browser admin,event",
                                  "browser-portal-voter browser portal/a.robot,portal/b.robot"])  # fmt: skip
        matrix = json.loads(self.written["matrix"])
        self.assertEqual(matrix[1], {"shard": "plurality", "lanes": "plurality", "paths": "", "electorate": "1000",
                                     "credential_issuer": "none"})  # fmt: skip
        self.assertEqual((matrix[0]["electorate"], matrix[3]["credential_issuer"]), ("5", "test"))
        self.assertEqual(self.written["shards"], "core=core plurality=plurality stack-ballot=stack stack-tally=stack "
                                                 "browser-admin-event=browser browser-portal-voter=browser")  # fmt: skip
        self.assertEqual(self.written["lanes"], "core,plurality,stack,browser")

    def test_a_suite_file_runs_only_in_its_shards_and_only_that_file(self):
        # The workflow's own example: core and ballot-layout must not run.
        status, shards = self.pick("--paths", "portal/b.robot")
        self.assertEqual(status, 0, self.printed)
        self.assertEqual(shards, ["browser-portal-voter browser portal/b.robot"])
        self.assertEqual(json.loads(self.written["matrix"])[0]["paths"], "portal/b.robot")

    def test_families_narrow_the_core_shard_and_drop_shards_without_cases(self):
        status, shards = self.pick("--paths", "tally,event")
        self.assertEqual(status, 0, self.printed)
        self.assertEqual(shards, ["core core tally", "stack-tally stack tally", "browser-admin-event browser event"])
        self.assertEqual(self.pick("--lanes", "core,stack", "--paths", "ballot")[1],
                         ["core core ballot", "stack-ballot stack ballot"])  # fmt: skip
        self.assertEqual(self.written["lanes"], "core,stack")

    def test_a_test_name_runs_only_the_shard_that_holds_it(self):
        status, shards = self.pick("--test", "Tally stack")
        self.assertEqual(status, 0, self.printed)
        self.assertEqual(shards, ["stack-tally stack tally"])
        # Each shard runs only the parts where the filters select a case.
        self.assertEqual(self.pick("--include", "pr")[1],
                         ["browser-admin-event browser admin", "browser-portal-voter browser portal/a.robot"])  # fmt: skip
        self.assertEqual(self.pick("--lanes", "stack", "--exclude", "needs-credential-issuer", "--paths", "tally")[1],
                         ["stack-tally stack tally"])  # fmt: skip

    def test_the_browser_set_and_the_shards_issuer_decide_what_a_shard_selects(self):
        self.assertEqual(self.pick("--paths", "event", "--browser-set", "pr")[0], 1)
        self.assertIn("selects no case in any shard", self.printed)
        self.assertEqual(self.pick("--paths", "event")[1], ["browser-admin-event browser event"])
        # Portal no issuer needs a stack without the issuer: no planned shard can run it.
        self.assertEqual(self.pick("--test", "Portal no issuer")[0], 1)
        self.assertEqual(self.pick("--test", "Portal A")[1], ["browser-portal-voter browser portal/a.robot"])

    def test_the_plurality_shard_runs_when_asked_for_or_when_its_story_matches(self):
        self.assertEqual(self.pick("--lanes", "plurality")[1], ["plurality plurality -"])
        self.assertEqual(self.pick("--lanes", "plurality", "--paths", "tally")[1], ["plurality plurality -"])
        self.assertNotIn("plurality plurality -", self.pick("--paths", "tally")[1])
        self.assertEqual(self.pick("--test", "Plurality")[1], ["plurality plurality -"])

    def test_a_selection_of_no_case_or_an_unknown_family_or_lane_fails_and_writes_nothing(self):
        status, shards = self.pick("--lanes", "browser", "--paths", "tally")
        self.assertEqual((status, shards, self.written), (1, [], {}))
        self.assertEqual(self.pick("--test", "No such case")[0], 1)
        self.assertEqual(self.written, {})
        self.assertEqual(self.pick("--paths", "talley")[0], 2)
        self.assertEqual(self.pick("--paths", "../tally")[0], 2)
        self.assertEqual(self.pick("--lanes", "nightly")[0], 2)
        self.assertEqual(self.pick("--browser-set", "some")[0], 2)

    def test_the_real_plan_lists_every_family_and_lane(self):
        from scripts.e2e import selection

        shards = selection.plan_shards(selection.PLAN)
        battery = fixtures.ROOT / "scripts/e2e/robot/battery"
        families = {path.name for path in battery.iterdir()
                    if path.is_dir() and any(path.glob("*.robot"))}  # fmt: skip
        named = {path.split("/")[0] for shard in shards for path in shard["paths"]}
        self.assertEqual(named, families)
        self.assertEqual({lane for shard in shards for lane in shard["lanes"].split(",")},
                         {"core", "plurality", "stack", "browser"})  # fmt: skip
        self.assertLessEqual({shard.get("credential_issuer", "none") for shard in shards}, {"none", "test"})
        issuers = {shard["shard"] for shard in shards if shard.get("credential_issuer") == "test"}
        self.assertEqual(issuers, {"browser-portal-voter", "stack-tally"})
        # The refusal without an issuer keeps a shard without one.
        self.assertNotIn("stack-event", issuers)

    def test_the_plurality_shard_has_its_own_stack_and_a_thousand_voters(self):
        from scripts.e2e import selection

        shards = selection.plan_shards(selection.PLAN)
        (plurality,) = [shard for shard in shards if "plurality" in shard["lanes"].split(",")]
        self.assertEqual((plurality["lanes"], plurality["paths"], plurality["electorate"]), ("plurality", [], 1000))
        self.assertEqual([shard for shard in shards if "electorate" in shard], [plurality])
        workflow = (fixtures.ROOT / ".github/workflows/robot-election.yml").read_text()
        self.assertIn("STEP_ROBOT_ELECTORATE: ${{ matrix.electorate }}", workflow)
        self.assertIn("STEP_E2E_CREDENTIAL_ISSUER: ${{ matrix.credential_issuer }}", workflow)
        self.assertIn("--electorate", workflow)
        backend = (fixtures.ROOT / ".github/workflows/backend-e2e.yml").read_text()
        self.assertIn("scripts/e2e/run.sh --skip-images --skip-build --suite all", backend)
        self.assertNotIn("STEP_ROBOT_ELECTORATE", backend)

    def test_the_plan_job_selects_with_the_dispatch_filters_and_browser_set(self):
        workflow = (fixtures.ROOT / ".github/workflows/robot-election.yml").read_text()
        plan = workflow[workflow.index("\n  plan:\n"):workflow.index("\n  checks:\n")]
        for option in ('--include "$INCLUDE"', '--exclude "$EXCLUDE"', '--test "$TEST"', '--browser-set "$BROWSER_SET"'):
            self.assertIn(option, plan)
        self.assertIn("robotframework-", plan)

    def test_pull_requests_run_every_browser_case_and_strict_coverage_only_when_full(self):
        workflow = (fixtures.ROOT / ".github/workflows/robot-election.yml").read_text()
        self.assertIn("BROWSER_SET: ${{ inputs.browser_set || 'all' }}", workflow)
        self.assertIn("if [[ $BROWSER_SET == all ]]; then args+=(--nightly); fi", workflow)
        self.assertIn("mode=(--strict --require-integration --require-lanes core,stack,browser)", workflow)
        # A pr browser set is never a full run: its skipped browser cases would read as out of scope.
        self.assertIn('if [[ -z $LANES$PATHS$FILTERED && $BROWSER_SET == all ]]; then echo full=true;', workflow)
        self.assertNotIn("schedule:", workflow)


SYNTHETIC_SECRET = "Qz7Xw9Kp3Lm2Vb8NcR4t"
SYNTHETIC_JWT = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJyb2JvdC1wcm9iZSJ9.U2lnbmF0dXJlT2ZUaGVQcm9iZQ"


def fragments_left(text, secret, size=5):
    """Every run of `size` characters of `secret` that survives in `text`."""
    return [secret[i : i + size] for i in range(len(secret) - size + 1) if secret[i : i + size] in text]


class FailureSummaryTests(unittest.TestCase):
    OUTPUT = (
        "Importing the election event\n"
        "Error: Failed to create election event\n"
        "\n"
        "Caused by:\n"
        "    0: Invalid slate configuration: candidate 'c1' is in slates 'blue' and 'green'\n"
        "\n"
        "Stack backtrace:\n"
        + "".join(f"  {n}: frame::number_{n}\n             at /rust/src/f.rs:{n}:5\n" for n in range(400))
        + "\n"
        "Request sent with Authorization: Bearer abcdefghijklmnopqrstuvwxyz0123456789\n"
        "token eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJyb2JvdCJ9.c2lnbmF0dXJl and password SyntheticPass123\n"
    )

    def summary(self):
        from scripts.e2e.journeys import diagnostics

        with mock.patch.dict(os.environ, {"ROBOT_PROBE_PASSWORD": "SyntheticPass123"}):
            return diagnostics.summary(self.OUTPUT, tail_limit=400)

    def test_the_first_reason_leads_even_after_a_long_backtrace(self):
        text = self.summary()
        self.assertTrue(text.startswith("Error: Failed to create election event\nCaused by:\n    0: Invalid slate"))
        self.assertNotIn("frame::number_", text)
        self.assertLess(len(text), 1200)

    def test_tokens_and_credential_values_are_masked(self):
        text = self.summary()
        for secret in ("abcdefghijklmnopqrstuvwxyz0123456789", "eyJhbGciOiJIUzI1NiJ9", "SyntheticPass123"):
            self.assertNotIn(secret, text)
        self.assertIn("Bearer <redacted token>", text)
        self.assertIn("password <redacted>", text)

    def test_a_secret_straddling_either_cut_leaves_no_fragment(self):
        from scripts.e2e.journeys import diagnostics

        prefix = "Error: refused\n- "
        head = prefix + "a" * (300 - len(prefix) - 8) + SYNTHETIC_SECRET + "\n"
        tail = "later line " + SYNTHETIC_SECRET + "b" * 92 + "\n"
        with mock.patch.dict(os.environ, {"ROBOT_PROBE_SECRET": SYNTHETIC_SECRET}):
            self.assertIn(SYNTHETIC_SECRET[:8], (head + tail)[:300])
            text = diagnostics.summary(head + tail, head_limit=300, tail_limit=100)
        self.assertIn("[...]", text)
        self.assertEqual(fragments_left(text, SYNTHETIC_SECRET), [])

    def test_a_token_straddling_the_tail_cut_leaves_no_segment(self):
        from scripts.e2e.journeys import diagnostics

        output = "Error: refused\n\nsent " + SYNTHETIC_JWT + "c" * 60 + "\n"
        text = diagnostics.summary(output, tail_limit=70)
        for segment in SYNTHETIC_JWT.split("."):
            self.assertEqual(fragments_left(text, segment), [])

    def test_a_long_head_is_cut_but_never_dropped(self):
        from scripts.e2e.journeys import diagnostics

        output = "Error: first reason\n" + "".join(f"- detail {n}\n" for n in range(2000))
        text = diagnostics.summary(output, head_limit=300, tail_limit=100)
        self.assertTrue(text.startswith("Error: first reason\n- detail 0"))
        self.assertIn("[...]", text)


class WorkflowShardTests(unittest.TestCase):
    def workflow(self):
        return (fixtures.ROOT / ".github/workflows/robot-election.yml").read_text()

    def test_the_matrix_and_the_aggregate_derive_from_the_plan(self):
        workflow = self.workflow()
        self.assertIn("include: ${{ fromJSON(needs.plan.outputs.matrix) }}", workflow)
        self.assertIn("ROBOT_SHARDS: ${{ needs.plan.outputs.shards }}", workflow)
        self.assertIn("--plan scripts/e2e/battery-shards.json", workflow)
        self.assertNotIn("- shard:", workflow)

    @needs_robot
    def test_the_preflight_collects_every_battery_test_module(self):
        from scripts.e2e import preflight
        from scripts.e2e.robot.battery.coverage import check_harness

        battery = sorted((fixtures.ROOT / "scripts/e2e/robot/battery").rglob("test_*.py"))
        names = {".".join(p.relative_to(fixtures.ROOT).with_suffix("").parts) for p in battery}
        self.assertTrue(battery)
        self.assertLessEqual(names, set(preflight.modules()))
        self.assertIn("scripts.e2e.test_robot", preflight.modules())
        self.assertNotIn("scripts.e2e.journeys.test_journeys", preflight.modules())
        self.assertEqual(check_harness.preflight_problems(), [])
        with tempfile.TemporaryDirectory() as directory:
            workflow = Path(directory) / "robot-election.yml"
            workflow.write_text("run: python3 -m unittest scripts.e2e.test_robot -v\n")
            problems = check_harness.preflight_problems(workflow)
        self.assertTrue(any("does not run python3 -m scripts.e2e.preflight" in p for p in problems))

    def test_the_aggregate_reports_every_unsuccessful_dependency(self):
        import re

        header = re.search(r"\n  coverage:\n((?:    .*\n)+?)    steps:", self.workflow()).group(1)
        self.assertIn("if: ${{ always() }}", header)
        self.assertIn("needs: [plan, checks, build, battery, embeds]", header)
        aggregate = self.workflow().split("\n  coverage:\n", 1)[1]
        # After the dependency check fails, GitHub skips steps with the default success condition.
        self.assertLess(aggregate.index("actions/checkout@"), aggregate.index("RESULTS: plan="))
        for job in ("plan", "checks", "build", "battery", "embeds"):
            self.assertIn(job + "=${{ needs." + job + ".result }}", aggregate)
        self.assertIn("${entry#*=} != success", aggregate)
        self.assertIn('exit "$status"', aggregate)

    def test_the_coverage_job_downloads_shard_reports_and_nothing_else(self):
        import fnmatch
        import re

        from scripts.e2e import selection

        workflow = self.workflow()
        shards = [row["shard"] for row in selection.plan_shards()]
        coverage = workflow[workflow.index("\n  coverage:\n"):]
        battery = workflow[workflow.index("\n  battery:\n"):workflow.index("\n  coverage:\n")]
        uploaded = re.findall(r"name: (robot-election-[\w${}. -]+)", workflow)
        self.assertEqual(sum("matrix.shard" in name for name in uploaded), 2)
        reports = sorted({name.replace("${{ matrix.shard }}", shard) for name in uploaded if "matrix.shard" in name
                          for shard in shards})  # fmt: skip
        builds = sorted({name for name in uploaded if "matrix.shard" not in name and not name.endswith("-coverage")})
        self.assertEqual(len(reports), len(shards))
        self.assertEqual(builds, ["robot-election-binaries", "robot-election-images"])
        (pattern,) = re.findall(r"pattern: (\S+)", coverage)
        self.assertTrue(all(fnmatch.fnmatch(name, pattern) for name in reports))
        self.assertFalse(any(fnmatch.fnmatch(name, pattern) for name in builds))
        prefix = re.search(r"--shard-prefix (\S+)", coverage).group(1)
        self.assertEqual(sorted(prefix + shard for shard in shards), reports)
        downloads = re.findall(r"download-artifact@\S+.*\n\s+with:\n\s+name: (\S+)", battery)
        self.assertEqual(downloads, ["robot-election-binaries", "robot-election-images"])
        self.assertNotIn("pattern:", battery)
        self.assertIn("background-seed.json", battery)

    def test_the_coverage_job_requires_the_integration_account_and_every_planned_shard(self):
        workflow = self.workflow()
        self.assertIn("mode=(--strict --require-integration --require-lanes core,stack,browser)", workflow)
        self.assertIn('echo "::error::No report from planned shard(s): ${missing[*]}"', workflow)
        self.assertIn("selection.py --require", workflow)

    def test_only_image_fetches_retry_and_no_shard_continues_on_error(self):
        import re

        workflow = self.workflow()
        battery = workflow[workflow.index("\n  battery:\n"):workflow.index("\n  coverage:\n")]
        self.assertNotIn("continue-on-error", battery)
        self.assertNotIn("--rerunfailed", workflow)
        # The one continue-on-error is the optional registry login for the layer cache.
        self.assertEqual(len(re.findall("continue-on-error", workflow)), 1)
        self.assertIn("STEP_E2E_PULL_ATTEMPTS", battery)
        self.assertNotIn("schedule:", workflow)
        self.assertIn("pull_request:", workflow)

    def test_actions_are_pinned_to_commits(self):
        import re

        for action in re.findall(r"uses: (\S+)", self.workflow()):
            # A local action (./.github/actions/...) is versioned with the commit that uses it.
            if action.startswith("./"):
                continue
            self.assertRegex(action, r"@[0-9a-f]{40}$")


class FreeSpaceGateTests(unittest.TestCase):
    def gate(self, minimum, warning, *paths, github=False):
        environment = {k: v for k, v in os.environ.items() if k not in ("GITHUB_ACTIONS", "STEP_E2E_WARN_FREE_GB")}
        environment["STEP_E2E_MIN_FREE_GB"] = str(minimum)
        if warning is not None:
            environment["STEP_E2E_WARN_FREE_GB"] = str(warning)
        if github:
            environment["GITHUB_ACTIONS"] = "true"
        return subprocess.run(["bash", str(fixtures.ROOT / "scripts/e2e/free_space.sh"), "stack lane", *map(str, paths)],
                              env=environment, capture_output=True, text=True, check=False)  # fmt: skip

    def setUp(self):
        self.directory = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.directory)
        self.free_gb = shutil.disk_usage(self.directory).free // 1024**3

    def test_enough_space_passes_and_prints_what_it_measured(self):
        result = self.gate(0, 0, self.directory)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"Free space for the stack lane under {self.directory}: {self.free_gb}.", result.stdout)
        self.assertEqual(result.stderr, "")

    def test_less_than_the_minimum_fails_and_names_the_path(self):
        result = self.gate(self.free_gb + 1, None, self.directory)
        self.assertEqual(result.returncode, 1)
        self.assertIn(f"under {self.directory}; the stack lane needs {self.free_gb + 1} GB", result.stderr)

    def test_less_than_the_warning_level_only_warns(self):
        result = self.gate(0, self.free_gb + 1, self.directory)
        self.assertEqual(result.returncode, 0)
        self.assertIn("Warning: Only", result.stderr)
        result = self.gate(0, self.free_gb + 1, self.directory, github=True)
        self.assertEqual(result.returncode, 0)
        self.assertIn("::warning::Only", result.stdout)

    def test_missing_paths_are_skipped_and_bad_thresholds_refused(self):
        result = self.gate(10**6, None, self.directory / "absent", "")
        self.assertEqual((result.returncode, result.stdout), (0, ""))
        self.assertEqual(self.gate("3.5", None, self.directory).returncode, 2)

    def test_run_battery_knows_its_stack_lanes_before_the_gate_reads_them(self):
        script = (fixtures.ROOT / "scripts/e2e/run-battery.sh").read_text().splitlines()
        assigned = next(i for i, line in enumerate(script) if line.startswith("stack_lanes=false"))
        read = next(i for i, line in enumerate(script) if "$stack_lanes" in line)
        self.assertLess(assigned, read)


class ArtifactScanTests(unittest.TestCase):
    def test_tokens_and_configured_secrets_are_refused(self):
        from scripts.e2e.robot.battery.coverage import scan_artifacts

        secrets = scan_artifacts.configured_secrets()
        # A value several variables share is reported under all their names.
        (secret,) = [v for v, k in secrets.items() if "API_KEY_CLIENT_SECRET" in k.split(" or ")]
        environment = {}
        for line in (fixtures.ROOT / ".devcontainer/.env.development").read_text().splitlines():
            name, _, value = line.partition("=")
            if value and not name.startswith("#"):
                environment.setdefault(value.strip().strip("\"'"), set()).add(name.strip())
        self.assertEqual(set(secrets[secret].split(" or ")), environment[secret])
        token = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ2b3RlciJ9.c2lnbmF0dXJl"
        with tempfile.TemporaryDirectory() as directory:
            clean = Path(directory) / "clean"
            clean.mkdir()
            (clean / "output.xml").write_text("<msg>Voter 1 signed in.</msg>")
            self.assertEqual(list(scan_artifacts.findings(clean, secrets)), [])
            opening = '{"version":1,"issue_date":"x","config":{},"contests":[],"ballot_hash":"ab"}'
            for name, text in (
                ("token.xml", token),
                ("secret.log", f"x {secret} y"),
                ("download.json", opening),
                ("auditable-ballot.png", ""),
                ("choice.xml", '{"randomness": "12"}'),
            ):
                dirty = Path(directory) / name.split(".")[0]
                dirty.mkdir()
                (dirty / name).write_text(text)
                self.assertTrue(list(scan_artifacts.findings(dirty, secrets)), name)


class CoverageIndexTests(unittest.TestCase):
    FIELDS = "docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-fields.md"

    def stated(self, pattern):
        """A number the reviewed field index states in its prose, independent of the parser under test."""
        import re

        text = (fixtures.ROOT / self.FIELDS).read_text()
        return int(re.search(pattern, text).group(1))

    def test_the_reviewed_index_pins_rows_scopes_domains_and_levels(self):
        from scripts.e2e.robot.battery.coverage import coverage

        excluded = {}
        rows = coverage.index_rows(excluded=excluded, branch="OVCS")
        domains = [row for row in rows if row["discrete"]]
        self.assertEqual(coverage.BRANCH, coverage.BRANCHES[coverage.PRODUCT])
        self.assertEqual(len(rows), self.stated(r"(\d+) occur on OVCS"))
        self.assertEqual(len(domains), self.stated(r"On OVCS, (\d+) of the paths have a finite domain"))
        self.assertEqual(sum(len(row["discrete"]) for row in domains), self.stated(r"with (\d+) OVCS levels"))
        self.assertGreater(len({row["scope"] for row in rows}), 30)
        self.assertTrue(excluded)
        release = coverage.index_rows(excluded={}, branch="10.1")
        self.assertEqual(len(release), self.stated(r"(\d+) on release/10\.1"))

    def test_mixed_prose_and_branch_labelled_cells_keep_their_branch_levels(self):
        from scripts.e2e.robot.battery.coverage import coverage

        levels = {(r["scope"], r["field"]): r["discrete"] for r in coverage.index_rows(branch="OVCS")}
        release = {(r["scope"], r["field"]): r["discrete"] for r in coverage.index_rows(branch="10.1")}
        # 10.1 only: not an OVCS row.
        self.assertNotIn(("event.presentation", "number_format_policy"), levels)
        self.assertEqual(
            release[("event.presentation", "number_format_policy")],
            ["comma-period", "period-comma", "space-comma", "space-period", "apostrophe-period"],
        )
        # OVCS adds a credential signature.
        self.assertEqual(
            levels[("event.presentation", "voter_signing_policy")], ["no-signature", "with-signature", "with-credential"]
        )
        self.assertEqual(release[("event.presentation", "voter_signing_policy")], ["no-signature", "with-signature"])
        self.assertEqual(
            levels[("event.presentation", "voting_portal_datetime_format")],
            ["legacy-gb-24h", "iso-local", "us-12h", "locale-medium", "date-only", "custom"],
        )
        self.assertEqual(levels[("contest", "counting_algorithm")], ["plurality-at-large", "instant-runoff"])
        self.assertEqual(levels[("election", "num_allowed_revotes")], [])
        self.assertEqual(coverage.release_levels("`object`"), ([], ""))

    def test_the_runner_scripts_run_under_bash_3_2(self):
        from scripts.e2e.robot.battery.coverage import check_harness

        self.assertEqual(check_harness.bash_problems(), [])
        with tempfile.TemporaryDirectory() as directory:
            script = Path(directory) / "run.sh"
            script.write_text('mapfile -t a < f\ndeclare -A seen\necho "${name,,}"\n# mapfile in a comment\n')
            found = check_harness.bash_problems([script])
        self.assertEqual([p.split(": ", 1)[1] for p in found],
                         ["mapfile or readarray needs Bash 4", "associative array needs Bash 4",
                          "case conversion expansion needs Bash 4"])  # fmt: skip

    def test_libraries_keep_to_what_battery_election_defines(self):
        from scripts.e2e.robot.battery.coverage import check_harness

        self.assertEqual(check_harness.library_problems(), [])
        common = (check_harness.BATTERY / "common/BatteryElection.py").read_text()
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            (base / "common").mkdir()
            (base / "common/BatteryElection.py").write_text(common)
            (base / "tally").mkdir()
            (base / "tally/Stack.py").write_text(
                "class Stack(BatteryElection):\n"
                "    def store(self, election):\n"
                "        self.election = election['id']\n"
            )
            (base / "portal").mkdir()
            (base / "portal/Voter.py").write_text(
                "class Voter:\n"
                "    @property\n"
                "    def library(self):\n"
                '        return BuiltIn().get_library_instance("BatteryElection")\n'
                "    def area(self):\n"
                "        return self.library.area_id\n"
            )
            found = check_harness.library_problems(base)
        self.assertEqual(
            [problem.split(": ", 1)[1] for problem in found],
            ["reads BatteryElection.area_id, which BatteryElection does not define",
             "assigns BatteryElection.election, a read-only property"],
        )

    def test_service_names_equal_to_development_passwords_are_not_findings(self):
        from scripts.e2e.robot.battery.coverage import scan_artifacts

        secrets = {"trustee1": "TRUSTEE1_PASSWORD"}
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            (base / "services.txt").write_text("trustee1 running healthy 0\nb3 exited  1\n")
            (base / "down.log").write_text(" Container step-robot-x-trustee1-1  Removed\n")
            self.assertEqual(list(scan_artifacts.findings(base, secrets)), [])
            (base / "services.txt").write_text("trustee1 running healthy 0\nlogin trustee1\n")
            (base / "step-cli.log").write_text("password trustee1\n")
            found = sorted((p.name, d) for p, d in scan_artifacts.findings(base, secrets))
            self.assertEqual(found, [("services.txt", "value of TRUSTEE1_PASSWORD"),
                                     ("step-cli.log", "value of TRUSTEE1_PASSWORD")])  # fmt: skip
            scan_artifacts.redact_diagnostics(base)
            self.assertEqual((base / "services.txt").read_text().splitlines(),
                             ["trustee1 running healthy 0", scan_artifacts.DROPPED])  # fmt: skip

    def test_identifier_and_short_secret_values_are_refused_where_credentials_go(self):
        import base64

        from scripts.e2e.robot.battery.coverage import scan_artifacts

        secrets = {"trustee1": "TRUSTEE1_PASSWORD", "admin": "ADMIN_PORTAL_TEST_PASSWORD"}
        services = scan_artifacts.service_names()
        self.assertIn("trustee1", services)
        ordinary = (
            '<msg>Trustees: ["trustee1", "trustee2"] Error! Failed to start the key ceremony</msg>\n'
            "<msg>admin signed in to the admin portal as admin</msg>\n"
            "<msg>Container step-robot-x-trustee1-1 Started</msg>\n"
            "<msg>All 32 rows pass; the admin user passes the check. Passing trustee1 to the ceremony</msg>\n"
            '<msg>{"type": "password", "value": "", "user": "trustee1"}</msg>\n'
        )
        basic = base64.b64encode(b"admin:admin").decode()
        credentials = {
            "key=value": "<msg>connecting with password=trustee1</msg>",
            "HTML-escaped JSON": "<msg>{&quot;password&quot;: &quot;admin&quot;}</msg>",
            "JSON": '{"username": "admin", "password": "admin"}',
            "flag": "step-cli --password admin login",
            "key and space": "password trustee1",
            "URL user information": "postgres://postgres:trustee1@postgres/db",
            "Authorization": "Authorization: trustee1",
            "Basic credentials": f"Authorization: Basic {basic}",
            "Keycloak credential": '{"credentials": [{"type": "password", "value": "admin", "temporary": false}]}',
            "Keycloak credential, value first": '{"value": "trustee1", "temporary": false, "type": "password"}',
            "escaped JSON": '<msg>body: "{\\"username\\":\\"admin\\",\\"password\\":\\"admin\\"}"</msg>',
            "curl -u": "curl -sf -u admin:admin http://keycloak:8090/",
            "pass key": "pass=trustee1",
            "pw key": "pw: admin",
            "percent-encoded user information": "postgres://postgres:%74rustee1@postgres/db",
        }
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            (base / "output.xml").write_text(ordinary)
            self.assertEqual(list(scan_artifacts.findings(base, secrets, services)), [])
            for description, text in credentials.items():
                (base / "output.xml").write_text(ordinary + text)
                found = [d for _, d in scan_artifacts.findings(base, secrets, services)]
                self.assertEqual(len(found), 1, description)
                self.assertIn("where a credential goes", found[0], description)
            (base / "output.xml").write_text("password=Trustee1 and password=trustee10")
            self.assertEqual(list(scan_artifacts.findings(base, secrets, services)), [])

    def test_a_long_secret_is_still_refused_anywhere(self):
        from scripts.e2e.robot.battery.coverage import scan_artifacts

        secrets = scan_artifacts.configured_secrets()
        anywhere, _ = scan_artifacts.split_secrets(secrets, scan_artifacts.service_names())
        self.assertNotIn("TRUSTEE1_PASSWORD", anywhere.values())
        value, name = next(iter(anywhere.items()))
        with tempfile.TemporaryDirectory() as directory:
            (Path(directory) / "report.md").write_text(f"row {value} row")
            found = [d for _, d in scan_artifacts.findings(directory, secrets, scan_artifacts.service_names())]
        self.assertEqual(found, [f"value of {name}"])

    def test_the_harness_check_refuses_unknown_options(self):
        from scripts.e2e.robot.battery.coverage import check_harness

        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as refused:
            check_harness.main(["--require-layer-tag"])
        self.assertEqual(refused.exception.code, 2)

    def test_no_standalone_cargo_workspace_under_the_harness(self):
        from scripts.e2e.robot.battery.coverage import check_harness

        self.assertEqual(check_harness.stray_workspaces(), [])
        with tempfile.TemporaryDirectory() as directory:
            (Path(directory) / "Cargo.lock").write_text("")
            self.assertEqual(len(check_harness.stray_workspaces(Path(directory))), 1)


def usable_rustfmt():
    found = os.environ.get("RUSTFMT") or shutil.which("rustfmt") or shutil.which("rustfmt", path=str(Path.home() / ".cargo/bin"))
    if found and subprocess.run([found, "--version"], capture_output=True, check=False).returncode == 0:
        return found
    return None


class RustfmtProbeTests(unittest.TestCase):
    def setUp(self):
        from scripts.e2e.robot.battery.coverage import check_harness

        self.check_harness = check_harness
        self.directory = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.directory)
        self.example = self.directory / "example.rs"
        self.example.write_text("fn main() {}\n")

    def problems(self, required, path, rustfmt=None):
        environment = {"PATH": str(path)}
        if rustfmt:
            environment["RUSTFMT"] = rustfmt
        stderr = io.StringIO()
        with mock.patch.dict(os.environ, environment), contextlib.redirect_stderr(stderr):
            if not rustfmt:
                os.environ.pop("RUSTFMT", None)
            found = self.check_harness.rustfmt_problems(required, [self.example])
        return found, stderr.getvalue()

    def fake_proxy(self):
        bin_dir = self.directory / "bin"
        bin_dir.mkdir()
        proxy = bin_dir / "rustfmt"
        proxy.write_text("#!/bin/sh\necho \"error: 'rustfmt' is not installed for the toolchain '1.96.0'\" >&2\nexit 1\n")
        proxy.chmod(0o755)
        return bin_dir

    def test_an_absent_rustfmt_skips_with_a_note_or_fails_when_required(self):
        empty = self.directory / "empty"
        empty.mkdir()
        found, note = self.problems(False, empty)
        self.assertEqual(found, [])
        self.assertIn("Skipping the format check", note)
        found, _ = self.problems(True, empty)
        self.assertEqual(len(found), 1)
        self.assertIn("rustfmt is not installed", found[0])
        self.assertIn("rustup component add rustfmt", found[0])

    def test_a_rustup_proxy_without_the_component_is_not_usable(self):
        bin_dir = self.fake_proxy()
        found, note = self.problems(False, bin_dir)
        self.assertEqual(found, [])
        self.assertIn("not usable", note)
        self.assertIn("is not installed for the toolchain '1.96.0'", note)
        found, _ = self.problems(True, bin_dir)
        self.assertEqual(len(found), 1)
        self.assertIn("not usable", found[0])
        self.assertIn("the rustfmt component is missing", found[0])

    def test_a_working_rustfmt_passes_a_formatted_file_and_fails_a_badly_formatted_one(self):
        rustfmt = usable_rustfmt()
        if rustfmt is None:
            if os.environ.get("STEP_E2E_REQUIRE_RUSTFMT"):
                self.fail("STEP_E2E_REQUIRE_RUSTFMT is set but no usable rustfmt was found")
            self.skipTest("needs a usable rustfmt")
        empty = self.directory / "empty"
        empty.mkdir()
        self.assertEqual(self.problems(True, empty, rustfmt), ([], ""))
        self.example.write_text("fn main(){let x=1;println!(\"{}\",x);}\n")
        found, _ = self.problems(True, empty, rustfmt)
        self.assertEqual(len(found), 1)
        self.assertIn("rustfmt --check fails", found[0])
        self.assertIn("example.rs", found[0])


STRICTNESS_SUITE = """*** Settings ***
Library    ${CURDIR}/AuditProbe.py

*** Test Cases ***
Audit button shown
    [Tags]    lane-core
    [Template]    Checked through
    The audit button is shown
Audit button not shown
    [Tags]    lane-core
    Skip    not reachable here
Audit button in help
    [Tags]    lane-core
    Fail    the help dialog has no button

*** Keywords ***
Checked through
    [Arguments]    ${check}
    Run Keyword    ${check}

The audit button is shown
    IF    True
        Log    shown
        Audit Button Is Read
        RETURN
    END
"""
AUDIT_PROBE = "def audit_button_is_read():\n    pass\n"


# Skipped without Robot Framework, except where STEP_E2E_REQUIRE_ROBOT makes its absence an error.


class ScratchTests(unittest.TestCase):
    def setUp(self):
        from scripts.e2e.journeys import scratch

        self.scratch = scratch
        self.directory = tempfile.TemporaryDirectory()
        self.root = Path(self.directory.name) / "step-e2e-core"
        self.binary = Path(self.directory.name) / "bin" / "step-cli"
        self.binary.parent.mkdir()
        self.binary.write_bytes(b"\x7fELF" + b"0" * 4096)
        synthetic = {"STEP_E2E_TMP_ROOT": str(self.root), "SUPER_ADMIN_TENANT_ID": "tenant",
                     "HASURA_ENDPOINT": "http://hasura.invalid", "KEYCLOAK_URL": "http://keycloak.invalid",
                     "AWS_S3_PRIVATE_URI": "http://minio.invalid",
                     "STEP_E2E_OUTPUT_DIR": str(Path(self.directory.name) / "out")}  # fmt: skip
        patcher = mock.patch.dict(os.environ, synthetic)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.addCleanup(self.directory.cleanup)

    def test_sessions_share_the_executable_instead_of_copying_it(self):
        sessions = [self.scratch.private_directory("step-cli-") for _ in range(3)]
        links = [self.scratch.link_executable(self.binary, session) for session in sessions]
        self.assertTrue(all(session.parent == self.root for session in sessions))
        self.assertEqual(len({link.stat().st_ino for link in links}), 1)
        self.assertLess(self.scratch.usage(self.root), 2 * self.binary.stat().st_size)

    def test_a_link_across_file_systems_reuses_one_shared_copy(self):
        session = [self.scratch.private_directory("step-cli-") for _ in range(2)]
        real_link = os.link

        def refuse_the_bin_mount(source, target):
            if Path(source) == self.binary:
                raise OSError(18, "Invalid cross-device link")
            return real_link(source, target)

        with mock.patch("os.link", side_effect=refuse_the_bin_mount):
            first = self.scratch.link_executable(self.binary, session[0])
            second = self.scratch.link_executable(self.binary, session[1])
        self.assertEqual(first.stat().st_ino, second.stat().st_ino)
        self.assertEqual(len(list((self.root / "executables").rglob("step-cli"))), 1)
        self.assertEqual(first.read_bytes(), self.binary.read_bytes())

    def test_two_builds_of_equal_size_and_time_get_their_own_copies(self):
        other = Path(self.directory.name) / "other" / "step-cli"
        other.parent.mkdir()
        other.write_bytes(b"\x7fELF" + b"1" * 4096)
        stamp = self.binary.stat().st_mtime_ns
        os.utime(other, ns=(stamp, stamp))
        self.assertEqual((other.stat().st_size, other.stat().st_mtime_ns),
                         (self.binary.stat().st_size, self.binary.stat().st_mtime_ns))  # fmt: skip
        copies = [self.scratch.shared_copy(self.binary), self.scratch.shared_copy(other)]
        self.assertNotEqual(copies[0], copies[1])
        self.assertEqual([c.read_bytes() for c in copies], [self.binary.read_bytes(), other.read_bytes()])
        self.binary.write_bytes(b"\x7fELF" + b"2" * 4096)
        os.utime(self.binary, ns=(stamp, stamp))
        self.assertEqual(self.scratch.shared_copy(self.binary).read_bytes(), self.binary.read_bytes())

    def test_a_concurrent_first_use_waits_for_the_first_copy(self):
        cache = self.root / "executables" / self.scratch.digest(self.binary)
        cache.mkdir(parents=True)
        program = "import sys\nfrom scripts.e2e.journeys import scratch\nprint(scratch.shared_copy(sys.argv[1]))\n"
        with open(cache / ".lock", "w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            second = subprocess.Popen([sys.executable, "-c", program, str(self.binary)], cwd=fixtures.ROOT,
                                      stdout=subprocess.PIPE, text=True)  # fmt: skip
            with self.assertRaises(subprocess.TimeoutExpired):
                second.wait(timeout=1)
            self.assertEqual([p.name for p in cache.iterdir()], [".lock"])
            first = cache / self.binary.name
            shutil.copy2(self.binary, first)
        self.assertEqual(Path(second.communicate(timeout=30)[0].strip()), first)
        self.assertEqual(sorted(p.name for p in cache.iterdir()), [".lock", self.binary.name])

    def test_direct_use_without_a_lane_keeps_a_private_root_removed_at_exit(self):
        environment = {k: v for k, v in os.environ.items() if k not in ("STEP_E2E_TMP_ROOT", "TMPDIR")}
        environment["TMPDIR"] = self.directory.name
        program = (
            "import json, os, stat\n"
            "from pathlib import Path\n"
            "from scripts.e2e.journeys import client, scratch\n"
            f"sessions = [client.StepCli({str(self.binary)!r}) for _ in range(2)]\n"
            "for number, cli in enumerate(sessions):\n"
            "    (cli.directory / 'config').mkdir()\n"
            "    (cli.directory / 'config' / 'configuration.json').write_text(str(number))\n"
            "root = scratch.run_root()\n"
            "print(json.dumps({'root': str(root), 'mode': stat.S_IMODE(root.stat().st_mode),\n"
            "    'configs': [(c.directory / 'config' / 'configuration.json').read_text() for c in sessions],\n"
            "    'parents': sorted({str(c.directory.parent) for c in sessions}),\n"
            "    'paths': len({str(c.binary) for c in sessions})}))\n"
        )
        result = subprocess.run([sys.executable, "-c", program], cwd=fixtures.ROOT, env=environment,
                                capture_output=True, text=True, check=True)  # fmt: skip
        seen = json.loads(result.stdout)
        root = Path(seen["root"])
        self.assertEqual(seen["mode"], 0o700)
        self.assertTrue(root.name.startswith("step-e2e-process-") and root.name != "step-e2e-process-")
        self.assertEqual(seen["parents"], [str(root)])
        self.assertEqual((seen["configs"], seen["paths"]), (["0", "1"], 2))
        self.assertFalse(root.exists())

    def test_trustee_names_that_match_secrets_still_identify_the_correct_keys(self):
        from scripts.e2e.journeys import client

        self.binary.write_text(
            "#!/bin/sh\n"
            "echo 'Trustee: name=first-test-name public_key=first-key'\n"
            "echo 'Trustee: name=second-test-name public_key=second-key'\n"
            "echo 'Success! Listed trustees, count: 2'\n"
        )
        self.binary.chmod(0o755)
        results = Path(self.directory.name) / "results"
        results.mkdir()
        secrets = {"TRUSTEE1_PASSWORD": "first-test-name", "TRUSTEE2_PASSWORD": "second-test-name"}
        with mock.patch.dict(os.environ, secrets), mock.patch.object(client, "OUTPUT", results):
            cli = client.StepCli(self.binary)
            self.addCleanup(cli.close)
            expected = {"first-test-name": "first-key", "second-test-name": "second-key"}
            self.assertEqual(cli.trustee_matches(expected), dict.fromkeys(expected, True))
            swapped = dict(zip(expected, reversed(list(expected.values()))))
            self.assertEqual(cli.trustee_matches(swapped), dict.fromkeys(expected, False))
            self.assertEqual(cli.trustee_matches({"unknown": "first-key"}), {})
            output = cli.step("list-trustees")
            for secret in secrets.values():
                self.assertNotIn(secret, output)
                self.assertNotIn(secret, cli.log.read_text())

    def test_the_step_cli_log_and_failure_hold_no_token_or_credential(self):
        from scripts.e2e.journeys import client
        from scripts.e2e.robot.battery.coverage import scan_artifacts

        secret = "SyntheticCliSecret42"
        printed = (
            f"Error! request failed\nAuthorization: Bearer {'k' * 40}\n"
            f"token {SYNTHETIC_JWT}\n"
            '{"access_token": "opaque-probe-value", "token_type": "Bearer"}\n'
            "x-hasura-admin-secret: probe-header-value\n"
            "Cookie: KEYCLOAK_SESSION=probe-session-value\n"
            f"client secret {secret}\n"
        )
        self.binary.write_text(f"#!/bin/sh\ncat <<'PRINTED'\n{printed}PRINTED\nexit 1\n")
        self.binary.chmod(0o755)
        results = Path(self.directory.name) / "results"
        results.mkdir()
        with mock.patch.dict(os.environ, {"ROBOT_PROBE_CLIENT_SECRET": secret}), \
                mock.patch.object(client, "OUTPUT", results):  # fmt: skip
            cli = client.StepCli(self.binary)
            self.addCleanup(cli.close)
            _, output = cli.run("step", "probe", "--auth-token", SYNTHETIC_JWT, check=False)
            with self.assertRaises(client.StepCliError) as failure:
                cli.run("step", "probe")
        log = (results / "step-cli.log").read_text()
        for text in (log, output, str(failure.exception)):
            for fragment in (secret, "opaque-probe-value", "probe-header-value", "probe-session-value", "k" * 20):
                self.assertNotIn(fragment, text)
            for segment in SYNTHETIC_JWT.split("."):
                self.assertEqual(fragments_left(text, segment), [])
        self.assertIn("Error! request failed", log)
        self.assertEqual(list(scan_artifacts.findings(results, {secret: "ROBOT_PROBE_CLIENT_SECRET"})), [])

    def test_a_session_is_removed_even_when_its_case_fails(self):
        from scripts.e2e.journeys import client

        cli = client.StepCli(self.binary)
        with self.assertRaises(RuntimeError):
            try:
                raise RuntimeError("the case failed")
            finally:
                cli.close()
        self.assertFalse(cli.directory.exists())
        self.assertTrue(self.binary.exists())

    def test_only_a_dedicated_root_is_ever_removed(self):
        self.assertEqual(self.scratch.dedicated_root(), self.root)
        with mock.patch.dict(os.environ, {"STEP_E2E_TMP_ROOT": tempfile.gettempdir()}):
            self.assertIsNone(self.scratch.dedicated_root())
        with mock.patch.dict(os.environ, {"STEP_E2E_TMP_ROOT": ""}):
            self.assertIsNone(self.scratch.dedicated_root())

    def test_a_full_disk_is_named_as_such(self):
        from scripts.e2e.journeys import client

        with mock.patch.object(self.scratch, "private_directory", side_effect=OSError(28, "No space left")):
            with self.assertRaisesRegex(client.StepCliError, "No space for a step-cli session: .* MiB free"):
                client.StepCli(self.binary)


@needs_robot
class LaneGuardTests(unittest.TestCase):
    def run_lane(self, minimum_mb):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "step-e2e-core"
            for name in ("a", "b"):
                (base / "suites").mkdir(exist_ok=True)
                (base / "suites" / f"{name}.robot").write_text(
                    f"*** Test Cases ***\nCase {name}\n    No Operation\n"
                )
            environment = {**os.environ, "STEP_E2E_TMP_ROOT": str(root), "TMPDIR": str(root),
                           "STEP_E2E_SUITE_MIN_FREE_MB": str(minimum_mb), "PYTHONDONTWRITEBYTECODE": "1"}  # fmt: skip
            output = base / "output.xml"
            subprocess.run([sys.executable, "-m", "robot", "--pythonpath", str(fixtures.ROOT), "--listener",
                            "scripts.e2e.journeys.lane_guard.LaneGuard", "--output", str(output), "--log", "NONE",
                            "--report", "NONE", "--console", "none", str(base / "suites")],
                           env=environment, check=False)  # fmt: skip
            from robot.api import ExecutionResult

            result = ExecutionResult(str(output))
            return result, root.exists()

    def test_the_run_root_is_removed_at_lane_end(self):
        result, root_left = self.run_lane(0)
        self.assertEqual([t.status for t in result.suite.all_tests], ["PASS", "PASS"])
        self.assertFalse(root_left)

    def test_a_full_disk_stops_the_lane_once_with_a_clear_message(self):
        result, _ = self.run_lane(10**9)
        first = result.suite.suites[0]
        self.assertIn("MiB free under the run root", first.message)
        self.assertEqual([t.status for t in result.suite.all_tests], ["FAIL", "FAIL"])
        self.assertNotIn("No space left on device", "\n".join(t.message for t in result.suite.all_tests))


class TempSiteTests(unittest.TestCase):
    def check(self, source):
        from scripts.e2e.robot.battery.coverage import check_harness

        with tempfile.TemporaryDirectory() as directory:
            (Path(directory) / "Library.py").write_text(source)
            return check_harness.temp_sites(Path(directory))

    def test_every_temporary_directory_is_listed_with_its_removal(self):
        sites, problems = self.check(
            "import shutil, tempfile\nclass L:\n    def open(self):\n"
            "        self.work = tempfile.mkdtemp()\n    def close(self):\n        shutil.rmtree(self.work)\n"
            "    def leak(self):\n        self.other = tempfile.mkdtemp()\n"
        )
        self.assertEqual(problems, [])
        self.assertIn("tempfile.mkdtemp -> self.work; line 6: shutil.rmtree(self.work)", sites[0])
        self.assertIn("tempfile.mkdtemp -> self.other; only with the run root at lane end", sites[1])

    def test_a_directory_outside_the_run_root_or_a_copied_executable_fails(self):
        _, problems = self.check(
            "import shutil, tempfile\n"
            "work = tempfile.mkdtemp(dir='/var/tmp')\n"
            "shutil.copy2(BIN_DIR / 'step-cli', work)\n"
            "inside = tempfile.mkdtemp(dir=scratch.run_root())\n"
        )
        self.assertEqual(len(problems), 2)
        self.assertIn(":2: tempfile.mkdtemp with its own dir=", problems[0])
        self.assertIn(":3: shutil.copy2(BIN_DIR / 'step-cli') copies an executable", problems[1])

    def test_the_real_libraries_keep_their_temporary_files_under_the_run_root(self):
        from scripts.e2e.robot.battery.coverage import check_harness

        sites, problems = check_harness.temp_sites()
        self.assertEqual(problems, [])
        self.assertFalse(any("journeys/client.py" in site for site in sites))


@needs_robot
class ShardPartitionTests(unittest.TestCase):
    def problems(self, matrix):
        from scripts.e2e.robot.battery.coverage import check_harness

        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory) / "battery"
            (base / "portal").mkdir(parents=True)
            for name, lane in (("layout", "browser"), ("voter", "browser"), ("rules", "core")):
                (base / "portal" / f"{name}.robot").write_text(
                    f"*** Test Cases ***\n{name} case\n    [Tags]    lane-{lane}\n    No Operation\n"
                )
            plan = Path(directory) / "battery-shards.json"
            plan.write_text(json.dumps({"shards": [{"shard": shard, "lanes": lanes, "paths": [] if paths == "''" else [paths]}
                                        for shard, lanes, paths in matrix]}))  # fmt: skip
            workflow = Path(directory) / "robot-election.yml"
            workflow.write_text(f"run: selection.py --plan {plan.name}\n"
                                + "".join(f"{line}\n" for line in check_harness.DERIVED.values()))  # fmt: skip
            return check_harness.shard_problems(plan, workflow, base, plurality=Path(directory) / "none.robot")

    def test_every_case_lands_in_exactly_one_shard_of_its_lane(self):
        split = [("core", "core", "''"), ("layout", "browser", "portal/layout.robot"),
                 ("voter", "browser", "portal/voter.robot")]  # fmt: skip
        self.assertEqual(self.problems(split), [])
        missing = self.problems(split[:2])
        self.assertEqual(len(missing), 1)
        self.assertIn("'voter case' (lane-browser) runs in 0 shards", missing[0])
        twice = self.problems(split + [("portal", "browser", "portal")])
        self.assertEqual(len(twice), 2)
        self.assertTrue(all("runs in 2 shards" in p for p in twice))

    def test_a_suite_lane_agrees_with_the_libraries_it_loads(self):
        from scripts.e2e.robot.battery.coverage import check_harness

        with tempfile.TemporaryDirectory(dir=fixtures.ROOT / "scripts/e2e") as directory:
            base = Path(directory)
            (base / "Stack.py").write_text("def run():\n    from scripts.e2e.journeys import client\n")
            (base / "Indirect.py").write_text("from .Stack import run\n")
            (base / "Pure.py").write_text("import json\n")
            (base / "stack.resource").write_text("*** Settings ***\nLibrary    Indirect.py\n")
            suites = {
                "stack_via_resource": ("stack", "Resource    stack.resource"),
                "stack_pure": ("stack", "Library    Pure.py"),
                "core_pure": ("core", "Library    Pure.py"),
                "core_stack": ("core", "Library    ${CURDIR}/Stack.py"),
            }
            for name, (lane, setting) in suites.items():
                (base / f"{name}.robot").write_text(
                    f"*** Settings ***\n{setting}\n\n*** Test Cases ***\n{name}\n"
                    f"    [Tags]    lane-{lane}\n    No Operation\n"
                )
            problems = check_harness.runtime_problems(base)
        self.assertEqual(len(problems), 2)
        self.assertIn("stack_pure.robot: ['lane-stack'] but no library reaches", problems[1])
        self.assertIn("core_stack.robot: lane-core but imports Stack.py", problems[0])
        self.assertEqual(check_harness.runtime_problems(), [])

    def test_the_real_shards_partition_the_battery(self):
        from scripts.e2e.robot.battery.coverage import check_harness

        self.assertEqual(check_harness.shard_problems(), [])


@needs_robot
class CoverageStrictnessTests(unittest.TestCase):
    """Genuine Robot outputs: an executed run, a --dryrun and a run with no test."""

    @classmethod
    def setUpClass(cls):
        from scripts.e2e.robot.battery.coverage import coverage

        cls.coverage = coverage
        cls.directory = tempfile.TemporaryDirectory()
        base = Path(cls.directory.name)
        cls.suite = base / "audit.robot"
        cls.suite.write_text(STRICTNESS_SUITE)
        (base / "AuditProbe.py").write_text(AUDIT_PROBE)
        cls.outputs = {}
        for name, extra in (("run", []), ("dry", ["--dryrun"]), ("empty", ["--include", "none"])):
            lane = base / name / "core"
            lane.mkdir(parents=True)
            subprocess.run(
                [sys.executable, "-m", "robot", "--output", str(lane / "output.xml"), "--log", "NONE",
                 "--report", "NONE", "--runemptysuite", "--console", "none", *extra, str(cls.suite)],
                env={**os.environ, "PYTHONDONTWRITEBYTECODE": "1"}, check=False,
            )  # fmt: skip
            cls.outputs[name] = lane / "output.xml"
        battery = base / "battery"
        (battery / "probe").mkdir(parents=True)
        entry = dict(scope="election.presentation", field="audit_button_cfg", layer="portal-behaviour",
                     state="observed", kind="configurable", suite=str(cls.suite), rationale="probe")  # fmt: skip
        evidence = [
            dict(entry, value="show", case="Audit button shown"),
            dict(entry, value="not-show", case="Audit button not shown"),
            dict(entry, value="show-in-help", case="Audit button in help"),
            dict(scope="election", field="eml", value="*", layer="service-behaviour",
                 state="unreachable", kind="output", reason="no-release-reader",
                 rationale="packages/sequent-core/src/ballot.rs:1"),  # fmt: skip
        ]
        (battery / "probe" / "evidence.json").write_text(json.dumps(evidence))
        cls.battery = battery

    @classmethod
    def tearDownClass(cls):
        cls.directory.cleanup()

    def report(self, outputs, lanes=("core",), browser_set="all"):
        scope = self.coverage.RunScope(tuple(lanes), browser_set)
        report = self.coverage.build_report(outputs, scope, base=self.battery)
        rows = {(r["scope"], r["field"]): r for r in report["rows"]}
        return report, rows

    def test_executed_verdicts_keep_pass_skip_and_fail_apart(self):
        report, rows = self.report([self.outputs["run"]])
        values = rows[("election.presentation", "audit_button_cfg")]["value_classes"]
        self.assertEqual(values, {"show": "verified", "not-show": "skipped", "show-in-help": "failed"})
        failures = "\n".join(report["failures"])
        self.assertIn("value not-show not verified (skipped)", failures)
        self.assertIn("value show-in-help not verified (failed)", failures)
        self.assertNotIn("value show not verified", failures)

    def test_a_genuine_dry_run_output_verifies_nothing(self):
        report, rows = self.report([self.outputs["dry"]])
        values = rows[("election.presentation", "audit_button_cfg")]["value_classes"]
        self.assertEqual(set(values.values()), {"not run in scope"})
        self.assertEqual(report["totals"]["verified (case passed)"], 0)
        self.assertTrue(any("holds no executed test" in f for f in report["failures"]))

    def test_an_output_without_tests_and_a_missing_lane_fail(self):
        report, _ = self.report([self.outputs["empty"]], lanes=("core", "stack"))
        self.assertTrue(any("holds no executed test" in f for f in report["failures"]))
        self.assertTrue(any("Lane stack was required" in f for f in report["failures"]))
        report, _ = self.report([])
        self.assertTrue(any("No Robot output.xml" in f for f in report["failures"]))

    def test_an_output_cut_off_by_a_dying_run_names_its_lane(self):
        with tempfile.TemporaryDirectory() as directory:
            cut = Path(directory) / "browser" / "output.xml"
            cut.parent.mkdir()
            data = self.outputs["run"].read_bytes()
            cut.write_bytes(data[: len(data) // 2])
            report, _ = self.report([cut], lanes=("browser",))
        problems = [f for f in report["failures"] if "unreadable" in f]
        self.assertEqual(len(problems), 1)
        self.assertTrue(problems[0].startswith("Lane browser: "))

    def test_a_failing_case_fails_strict_even_when_no_row_needs_it(self):
        report, _ = self.report([self.outputs["run"]])
        suite = self.coverage.relative(self.suite)
        self.assertIn(f"{suite}: 'Audit button in help' is FAIL", report["failures"])
        self.assertIn(f"{suite}: 'Audit button not shown' is SKIP", report["failures"])

    def test_every_case_is_referenced_or_listed_as_supplementary_with_a_reason(self):
        with tempfile.TemporaryDirectory() as directory:
            battery = Path(directory) / "battery"
            shutil.copytree(self.battery, battery)
            (battery / "extra").mkdir()
            (battery / "extra" / "extra.robot").write_text(
                "*** Test Cases ***\nLonely case\n    [Tags]    lane-core\n    No Operation\n"
            )
            suite = self.coverage.relative(battery / "extra" / "extra.robot")
            listing = battery / "coverage" / "supplementary.json"
            listing.parent.mkdir()

            def problems():
                self.coverage._SUITES.clear()
                found = self.coverage.build_report([], self.coverage.RunScope(("core",), "all"), base=battery)
                return [p for p in found["problems"] if "Lonely" in p or "Gone" in p]

            self.assertTrue(any("'Lonely case' is named by no evidence" in p for p in problems()))
            listing.write_text(json.dumps([{"suite": suite, "case": "Lonely case", "reason": ""}]))
            self.assertTrue(any("needs a reason" in p for p in problems()))
            listing.write_text(json.dumps([{"suite": suite, "case": "Lonely case", "reason": "harness check"}]))
            self.assertEqual(problems(), [])
            listing.write_text(json.dumps([{"suite": suite, "case": "Gone", "reason": "harness check"}]))
            self.assertTrue(any("'Gone' is not in" in p for p in problems()))

    def test_a_missing_shard_is_named_and_fails_strict(self):
        with tempfile.TemporaryDirectory() as directory:
            shards = Path(directory) / "shards"
            present = shards / "robot-x-core-plurality" / "robot" / "core"
            present.mkdir(parents=True)
            shutil.copy(self.outputs["run"], present / "output.xml")
            arguments = ["--report-dir", str(Path(directory) / "out"), "--require-lanes", "core,stack",
                         "--shards-dir", str(shards), "--shard-prefix", "robot-x-",
                         "--expect-shard", "core-plurality=core", "--expect-shard", "stack-event=stack"]  # fmt: skip
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(self.coverage.main(["--strict", *arguments]), 1)
            failures = json.loads((Path(directory) / "out" / "coverage.json").read_text())["failures"]
        self.assertTrue(any(f.startswith("Shard stack-event, lane stack: no output.xml") for f in failures))
        self.assertFalse(any(f.startswith("Shard core-plurality") for f in failures))

    def test_the_strongest_evidence_keeps_refusals_and_read_backs_apart(self):
        entry = dict(scope="event.presentation", field="f", state="observed", value="x")
        classify = self.coverage.evidence_class
        self.assertEqual(classify(dict(entry, layer="portal-behaviour")), "behaviour")
        self.assertEqual(classify(dict(entry, layer="admin-authoring")), "admin authoring only")
        self.assertEqual(classify(dict(entry, layer="expected-refusal", value='refused: "y"')), "refusal only")
        builder = dict(entry, layer="core-library", value='core-library refusal reason: "y"')
        self.assertEqual(classify(builder), "refusal only")
        self.assertEqual(classify(dict(entry, layer="core-library", state="read-back")), "read-back only")
        report, rows = self.report([self.outputs["run"]])
        row = rows[("election.presentation", "audit_button_cfg")]
        self.assertEqual(row["evidence"], {"declared": "behaviour", "verified": "behaviour"})
        self.assertEqual(row["value_evidence"]["show-in-help"], {"declared": "behaviour", "verified": "none"})
        self.assertEqual(report["rows_by_evidence"]["verified"]["behaviour"], 1)

    def test_a_row_with_only_a_lane_core_pass_is_an_integration_gap(self):
        report, rows = self.report([self.outputs["run"]])
        row = rows[("election.presentation", "audit_button_cfg")]
        self.assertEqual(row["evidence"]["verified"], "behaviour")
        self.assertEqual(row["integration"]["verified"], "none")
        self.assertIn("election.presentation.audit_button_cfg", report["integration"]["gaps"]["verified"]["rows"])
        scope = self.coverage.RunScope(("core",), "all")
        strict = self.coverage.build_report([self.outputs["run"]], scope, base=self.battery, require_integration=True)
        self.assertIn("election.presentation.audit_button_cfg: has no stack or browser case (integration)",
                      strict["failures"])  # fmt: skip
        self.assertIn("election.presentation.audit_button_cfg: value show has no stack or browser case "
                      "(integration)", strict["failures"])  # fmt: skip

    def test_an_output_row_with_only_a_lane_core_pass_still_fails_integration(self):
        with tempfile.TemporaryDirectory() as directory:
            battery = Path(directory) / "battery"
            shutil.copytree(self.battery, battery)
            evidence = json.loads((battery / "probe" / "evidence.json").read_text())
            for entry in evidence:
                entry["kind"] = "output"
            (battery / "probe" / "evidence.json").write_text(json.dumps(evidence))
            scope = self.coverage.RunScope(("core",), "all")
            report = self.coverage.build_report([self.outputs["run"]], scope, base=battery, require_integration=True)
        self.assertIn("election.presentation.audit_button_cfg: has no stack or browser case (integration)",
                      report["failures"])  # fmt: skip
        self.assertEqual(report["integration"]["inaccessible"]["rows"][0][0], "election.eml")
        self.assertEqual(len(report["integration"]["inaccessible"]["rows"]), 1)

    def test_an_unreachable_entry_needs_a_known_reason_and_a_citation(self):
        entry = dict(scope="election", field="eml", value="*", layer="service-behaviour", state="unreachable",
                     kind="output", reason="no-release-reader", rationale="packages/sequent-core/src/ballot.rs:1",
                     origin="probe")  # fmt: skip
        known = {("election", "eml")}
        errors = self.coverage.entry_errors
        self.assertEqual(errors(entry, known), [])
        self.assertTrue(any("needs a reason" in e for e in errors({**entry, "reason": None}, known)))
        self.assertTrue(any("needs a reason" in e for e in errors({**entry, "reason": "an output"}, known)))
        self.assertTrue(any("file:line" in e for e in errors({**entry, "rationale": "no reader"}, known)))
        external = {**entry, "reason": "external-system-not-in-stack", "rationale": "the provider sends it"}
        self.assertTrue(any("names a system" in e for e in errors(external, known)))
        self.assertTrue(any("names a system" in e for e in errors({**external, "system": "anything"}, known)))
        self.assertEqual(errors({**external, "system": "telephony provider"}, known), [])
        for empty in ("", "-", " . "):
            blank = {**external, "system": "telephony provider", "rationale": empty}
            self.assertTrue(any("needs a rationale" in e for e in errors(blank, known)))
        made_up = {**entry, "rationale": "No reader (made/up/file.rs:1)."}
        self.assertTrue(any("made/up/file.rs, which is not a file" in e for e in errors(made_up, known)))
        beyond = {**entry, "rationale": "No reader (sequent-core/src/ballot.rs:3300-999999)."}
        self.assertTrue(any("beyond its" in e for e in errors(beyond, known)))
        within = {**entry, "rationale": "No reader (sequent-core/src/ballot.rs:2960-2965)."}
        self.assertEqual(errors(within, known), [])
        self.assertIsNone(self.coverage.inaccessible([{**entry, "reason": "an output"}]))

    def test_an_unreachable_entry_beside_evidence_for_the_same_row_or_value_is_structural(self):
        def problems(extra):
            with tempfile.TemporaryDirectory() as directory:
                battery = Path(directory) / "battery"
                shutil.copytree(self.battery, battery)
                evidence = json.loads((battery / "probe" / "evidence.json").read_text())
                (battery / "probe" / "evidence.json").write_text(json.dumps(evidence + extra))
                scope = self.coverage.RunScope(("core",), "all")
                report = self.coverage.build_report([self.outputs["run"]], scope, base=battery)
            return [p for p in report["problems"] if "is marked unreachable" in p]

        stale = dict(scope="election.presentation", field="audit_button_cfg", layer="portal-behaviour",
                     state="unreachable", kind="configurable", reason="not-exposed-on-service-or-portal",
                     rationale="packages/sequent-core/src/ballot.rs:1")  # fmt: skip
        self.assertEqual(problems([]), [])
        value = problems([dict(stale, value="show")])
        self.assertEqual(len(value), 1)
        self.assertIn("audit_button_cfg value show is marked unreachable", value[0])
        row = problems([dict(stale, value="*")])
        self.assertEqual(len(row), 1)
        self.assertIn("audit_button_cfg is marked unreachable", row[0])
        self.assertEqual(problems([dict(stale, value="not-a-level")]), [])

    def test_deleting_the_stack_mapping_of_an_editable_container_leaf_fails_integration(self):
        coverage = self.coverage
        # An editable container the OVCS admin and event families map with stack or browser cases.
        name = "tenant.settings.language_conf"
        scope = coverage.RunScope(("core", "stack", "browser"), "all")
        coverage._SUITES.clear()
        before = coverage.build_report([], scope, require_integration=True)
        self.assertNotIn(name, before["integration"]["gaps"]["declared"]["rows"])
        self.assertNotIn(f"{name}: has no stack or browser case (integration)", before["failures"])
        lane_core = next(
            e for e in coverage.load_evidence()[0]
            if "lane-core" in ((coverage.suite_cases(e["suite"]) or {}).get(e["case"]) or [])
        )
        with tempfile.TemporaryDirectory() as directory:
            battery = Path(directory) / "battery"
            shutil.copytree(coverage.BATTERY, battery, ignore=shutil.ignore_patterns("__pycache__"))
            mapped = 0
            for path in battery.glob("*/evidence.json"):
                entries = json.loads(path.read_text())
                kept = [e for e in entries if (e["scope"], e["field"]) != ("tenant.settings", "language_conf")]
                mapped += len(entries) - len(kept)
                if path.parent.name == "admin":
                    kept.append(dict(scope="tenant.settings", field="language_conf", value="object",
                                     layer=lane_core["layer"], state="observed", kind="container",
                                     suite=lane_core["suite"], case=lane_core["case"], rationale="core only"))  # fmt: skip
                path.write_text(json.dumps(kept))
            self.assertGreater(mapped, 0)
            after = coverage.build_report([], scope, base=battery, require_integration=True)
        row = next(r for r in after["rows"] if f"{r['scope']}.{r['field']}" == name)
        self.assertEqual([e["kind"] for e in row["entries"]], ["container"])
        self.assertIsNone(row["integration"]["inaccessible"])
        self.assertIn(name, after["integration"]["gaps"]["declared"]["rows"])
        self.assertIn(f"{name}: has no stack or browser case (integration)", after["failures"])

    def test_a_stack_read_back_satisfies_integration_as_a_read_back(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            battery = base / "battery"
            shutil.copytree(self.battery, battery)
            (base / "AuditProbe.py").write_text(AUDIT_PROBE)
            suite = base / "stored.robot"
            suite.write_text(
                "*** Settings ***\nLibrary    ${CURDIR}/AuditProbe.py\n\n*** Test Cases ***\n"
                "Stored audit button read back\n    [Tags]    lane-stack\n    Audit Button Is Read\n"
            )
            evidence = json.loads((battery / "probe" / "evidence.json").read_text())
            evidence.append(dict(scope="election.presentation", field="audit_button_cfg", value="show",
                                 layer="import-persistence-publication-contract", state="read-back",
                                 kind="configurable", suite=str(suite), case="Stored audit button read back",
                                 rationale="probe"))  # fmt: skip
            (battery / "probe" / "evidence.json").write_text(json.dumps(evidence))
            output = base / "stack" / "output.xml"
            subprocess.run([sys.executable, "-m", "robot", "--output", str(output), "--log", "NONE",
                            "--report", "NONE", "--console", "none", str(suite)], check=False)  # fmt: skip
            self.coverage._SUITES.clear()
            scope = self.coverage.RunScope(("core", "stack"), "all")
            report = self.coverage.build_report([self.outputs["run"], output], scope, base=battery)
        row = next(r for r in report["rows"] if r["field"] == "audit_button_cfg")
        self.assertEqual(row["integration"]["verified"], "read-back only")
        self.assertEqual(row["value_integration"]["show"]["verified"], "read-back only")
        self.assertEqual(row["evidence"]["verified"], "behaviour")
        self.assertNotIn("election.presentation.audit_button_cfg", report["integration"]["gaps"]["verified"]["rows"])
        self.assertIn(["election.presentation.audit_button_cfg", "not-show"],
                      report["integration"]["gaps"]["verified"]["values"])  # fmt: skip

    def test_a_report_crediting_admin_authoring_holds_no_credential_shape(self):
        from scripts.e2e.robot.battery.coverage import scan_artifacts

        stand_in = {"admin": "ROBOT_PROBE_PASSWORD"}
        self.assertTrue(scan_artifacts.positioned('"passing": "admin authoring only"', stand_in))
        with tempfile.TemporaryDirectory() as directory:
            battery = Path(directory) / "battery"
            shutil.copytree(self.battery, battery)
            evidence = json.loads((battery / "probe" / "evidence.json").read_text())
            for entry in evidence:
                if entry["field"] == "audit_button_cfg":
                    entry["layer"] = "admin-authoring"
            (battery / "probe" / "evidence.json").write_text(json.dumps(evidence))
            report = self.coverage.build_report([self.outputs["run"]], self.coverage.RunScope(("core",), "all"),
                                                base=battery)  # fmt: skip
            row = next(r for r in report["rows"] if r["field"] == "audit_button_cfg")
            self.assertEqual(row["evidence"]["verified"], "admin authoring only")
            written = Path(directory) / "coverage"
            written.mkdir()
            (written / "coverage.json").write_text(json.dumps(report, indent=2, default=self.coverage.serializable))
            (written / "coverage.md").write_text(self.coverage.markdown(report))
            self.assertEqual(list(scan_artifacts.findings(written, stand_in)), [])

    def test_unreachable_is_never_verified(self):
        report, rows = self.report([self.outputs["run"]])
        self.assertEqual(rows[("election", "eml")]["class"], "unreachable")
        self.assertEqual(report["totals"]["verified (case passed)"], 1)
        self.assertEqual(report["totals"]["unreachable (rationale only)"], 1)

    def test_cases_outside_the_declared_scope_are_reported_not_failed(self):
        report, rows = self.report([], lanes=("stack",))
        values = rows[("election.presentation", "audit_button_cfg")]["value_classes"]
        self.assertEqual(set(values.values()), {"outside run scope"})
        self.assertFalse(any("audit_button_cfg" in f for f in report["failures"]))
        self.assertIn("lanes stack", report["scope"])

    def test_pr_browser_scope_excludes_untagged_browser_cases(self):
        scope = self.coverage.RunScope(("browser",), "pr")
        self.assertTrue(scope.includes(["lane-browser", "pr"]))
        self.assertFalse(scope.includes(["lane-browser", "nightly"]))
        self.assertIn("PR subset", scope.label())
        self.assertTrue(self.coverage.RunScope(("browser",), "all").includes(["lane-browser"]))

    def test_strict_mode_exits_non_zero_without_outputs(self):
        with tempfile.TemporaryDirectory() as directory:
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                status = self.coverage.main(["--strict", "--require-lanes", "core", "--report-dir", directory])
        self.assertEqual(status, 1)


class PortalOverlayTests(unittest.TestCase):
    OVERLAY = ".devcontainer/docker-compose-robot-portal.yml"

    def test_every_compose_call_in_run_battery_follows_the_env_file_and_the_libraries_export(self):
        script = (fixtures.ROOT / "scripts/e2e/run-battery.sh").read_text()
        body = script.index("\nif $dry_only; then")
        first_call = min(i for i in (script.find(call, body) for call in ("\ncompose ", " compose ", "docker compose",
                                                                         "image_plan "))
                         if i >= 0)  # fmt: skip
        self.assertLess(script.index("export STEP_E2E_ROBOT_LIBRARIES=$libraries"), first_call)
        self.assertLess(script.index("[[ -f .devcontainer/.env ]] || cp .devcontainer/.env.development"), first_call)
        self.assertNotIn("/nonexistent", script)

    def test_a_kept_run_is_removed_only_through_a_configuration_compose_can_read(self):
        # Compose's down on an unreadable configuration removes the project named in
        # .devcontainer/.env instead: a developer's stack.
        battery = (fixtures.ROOT / "scripts/e2e/run-battery.sh").read_text()
        down = battery[battery.index("\nif $down; then"):]
        down = down[: down.index("\nfi\n")]
        self.assertLess(down.index("export STEP_E2E_ROBOT_LIBRARIES="), down.index("scripts/e2e/run.sh --down"))
        run = (fixtures.ROOT / "scripts/e2e/run.sh").read_text()
        teardown = run[run.index("\nteardown() {"):]
        teardown = teardown[: teardown.index("\n}\n")]
        self.assertLess(teardown.index("compose config --quiet"), teardown.index("compose down"))
        self.assertIn("teardown || exit 1", run)

    @needs_docker
    def test_the_browser_service_mounts_the_real_robot_libraries(self):
        self.assertEqual(compose_config(libraries=False)[0], 0)
        self.assertNotEqual(compose_config(self.OVERLAY, libraries=False)[0], 0)
        status, services, directory = compose_config(self.OVERLAY)
        self.assertEqual(status, 0)
        libraries = [m for m in services["portal-browser"]["volumes"] if m["target"] == "/opt/robot-framework"]
        self.assertEqual([(m["source"], m.get("read_only")) for m in libraries], [(directory, True)])
        for name in ("voting-portal", "admin-portal", "portal-browser"):
            with self.subTest(service=name):
                self.assertFalse(services[name].get("ports"))
                self.assertFalse(services[name].get("container_name"))
        self.assertEqual(services["admin-portal"]["network_mode"], "service:voting-portal")
        self.assertEqual(services["driver"]["environment"]["PORTAL_BROWSER_WS_ENDPOINT"], "ws://voting-portal:3333/")
        self.assertEqual(services["driver"]["environment"]["ADMIN_PORTAL_URL"], "http://localhost:3002")

    @needs_docker
    def test_the_portal_images_take_the_run_tag_and_default_to_local(self):
        services = compose_config(self.OVERLAY, environment={"STEP_E2E_IMAGE_TAG": ""})[1]
        self.assertEqual(services["voting-portal"]["image"], "step-backend-e2e-voting-portal:local")
        services = compose_config(self.OVERLAY, environment={"STEP_E2E_IMAGE_TAG": "mine"})[1]
        self.assertEqual(services["admin-portal"]["image"], "step-backend-e2e-admin-portal:mine")
        # The backend images keep their names whatever the tag.
        self.assertEqual(services["keycloak"]["image"], "step-backend-e2e-keycloak:local")

    def test_the_portal_nginx_keeps_the_headers_dockerfile_prod_adds(self):
        dockerfile = (fixtures.ROOT / "packages/Dockerfile.prod").read_text()
        portal = fixtures.ROOT / "scripts/e2e/robot/battery/portal"
        # This branch's overlay mounts the OVCS copies; the release-10.1 copies mirror 10.1's Dockerfile.prod.
        admin = (portal / "nginx-admin-portal.ovcs.conf").read_text()
        voting = (portal / "nginx-voting-portal.ovcs.conf").read_text()
        overlay = (fixtures.ROOT / ".devcontainer/docker-compose-robot-portal.yml").read_text()
        for name in ("nginx-admin-portal.ovcs.conf", "nginx-voting-portal.ovcs.conf"):
            self.assertIn(f"/battery/portal/{name}:/etc/nginx/conf.d/default.conf:ro", overlay)
        for header in ("Cross-Origin-Opener-Policy same-origin always",
                       "Cross-Origin-Embedder-Policy require-corp always"):  # fmt: skip
            self.assertIn(header, dockerfile)
            self.assertIn(f"add_header {header};", admin)
        self.assertIn('Permissions-Policy "display-capture=()" always', dockerfile)
        self.assertIn('add_header Permissions-Policy "display-capture=()" always;', voting)
        self.assertIn("listen 3002;", admin)
        self.assertIn("listen 3000;", voting)
        for conf in (admin, voting):
            self.assertIn("include /etc/nginx/default.d/*.conf;", conf)


@needs_robot
class FamilyOpenRuleTests(unittest.TestCase):
    def test_open_rules_cover_a_pair_without_counting_as_coverage(self):
        from scripts.e2e.robot.battery.coverage import coverage

        factors = [dict(name=n, levels=["a", "b"]) for n in "PQRST"]
        base = dict(zip("PQRST", "aaaaa"))
        rows = [dict(id=f"R{n}", case="none", settings=dict(base, **{k: "b" for k in flip}),
                     expected="x", state="observed", layer="core")
                for n, flip in enumerate(["", "PQ", "PRS", "QRT", "PST", "QS", "RT", "PT", "QT", "RS"])]
        family = dict(name="probe", suite="nowhere.robot", fixed_intention="x", factors=factors,
                      rows=[r for r in rows if not (r["settings"]["P"] == "b" and r["settings"]["Q"] == "b")],
                      open_rules=[dict(id="O1", case="none", settings=dict(base, P="b", Q="b"),
                                       question="Should a ranked count include the paper count?")],
                      four_corners=[{"factors": ["P", "Q"], "rows": ["R0", "R0", "R0", "R0"]}])
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "family.json"
            path.write_text(json.dumps(family))
            result = coverage.check_family(path, {}, coverage.RunScope(("core",), "all"))
        pair = next(p for p in result["pairs"] if p["factors"] == ["P", "Q"] and p["levels"] == ['"b"', '"b"'])
        self.assertEqual((pair["rows"], pair["open_rules"], pair["infeasible"]), ([], ["O1"], False))
        self.assertFalse(any("pair P=" in e and 'Q="b"' in e for e in result["errors"]))
        self.assertEqual([r["id"] for r in result["open_rules"]], ["O1"])
        self.assertNotIn("O1", result["rows"])
        self.assertFalse(any("O1" in f for f in result["failures"]))
        layered = result["by_layer"]
        self.assertEqual(layered["rows"]["core"], len(family["rows"]))
        self.assertFalse(any("layer" in e for e in result["errors"]))
        self.assertEqual((layered["pairs_only_in_open_rules"], layered["infeasible_pairs"], layered["open_rules"]),
                         (1, 0, 1))  # fmt: skip
        self.assertEqual(layered["pairs"]["core"], layered["feasible_pairs"] - 1)
        del family["rows"][1]["layer"]
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "family.json"
            path.write_text(json.dumps(family))
            missing = coverage.check_family(path, {}, coverage.RunScope(("core",), "all"))
        self.assertIn(f"row {family['rows'][1]['id']} has no layer", " ".join(missing["errors"]))
        self.assertEqual(missing["by_layer"]["rows"]["core"], len(family["rows"]) - 1)

    def test_a_family_row_layer_must_match_its_case_lane(self):
        from scripts.e2e.robot.battery.coverage import coverage

        factors = [dict(name=n, levels=["a", "b"]) for n in "PQRST"]
        base = dict(zip("PQRST", "aaaaa"))
        with tempfile.TemporaryDirectory() as directory:
            suite = Path(directory) / "lanes.robot"
            suite.write_text("*** Test Cases ***\n"
                             "Counted in the library\n    [Tags]    lane-core\n    No Operation\n"
                             "Counted on the stack\n    [Tags]    lane-stack\n    No Operation\n"
                             "Seen in the portal\n    [Tags]    lane-browser\n    No Operation\n"
                             "Without a lane\n    No Operation\n")  # fmt: skip
            rows = [dict(id="R0", case="Counted in the library", layer="core"),
                    dict(id="R1", case="Counted on the stack", layer="service"),
                    dict(id="R2", case="Seen in the portal", layer="portal"),
                    dict(id="R3", case="Counted in the library", layer="service"),
                    dict(id="R4", case="Counted on the stack", layer="portal"),
                    dict(id="R5", case="Without a lane", layer="core")]  # fmt: skip
            for row in rows:
                row.update(settings=base, expected="x", state="observed")
            family = dict(name="probe", suite=str(suite), fixed_intention="x", factors=factors, rows=rows)
            path = Path(directory) / "family.json"
            path.write_text(json.dumps(family))
            coverage._SUITES.clear()
            errors = coverage.check_family(path, {}, coverage.RunScope(("core",), "all"))["errors"]
        lanes = [e.split(": ", 1)[1] for e in errors if "its case carries" in e]
        self.assertEqual(lanes, [
            "row R3 has layer 'service', but its case carries lane-core, not lane-stack",
            "row R4 has layer 'portal', but its case carries lane-stack, not lane-browser",
            "row R5 has layer 'core', but its case carries no lane tag, not lane-core",
        ])

    def test_family_rows_and_pairs_are_counted_by_their_layer(self):
        from scripts.e2e.robot.battery.coverage import coverage

        factors = [dict(name=n, levels=["a", "b"]) for n in "PQRST"]
        base = dict(zip("PQRST", "aaaaa"))
        rows = [dict(id=f"R{n}", case="none", settings=dict(base, **{k: "b" for k in flip}), expected="x",
                     state="observed", layer="service" if n % 2 else "core")
                for n, flip in enumerate(["", "PQ", "PRS", "QRT", "PST", "QS", "RT", "PT", "QT", "RS"])]  # fmt: skip
        rows[0]["layer"] = "browser"
        family = dict(name="probe", suite="nowhere.robot", fixed_intention="x", factors=factors, rows=rows,
                      infeasible_pairs=[dict(factors=dict(P="b", Q="b"), reason="probe")],
                      four_corners=[{"factors": ["P", "Q"], "rows": ["R0", "R0", "R0", "R0"]}])  # fmt: skip
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "family.json"
            path.write_text(json.dumps(family))
            result = coverage.check_family(path, {}, coverage.RunScope(("core",), "all"))
        self.assertIn("row R0 has layer 'browser'", " ".join(result["errors"]))
        layered = result["by_layer"]
        self.assertEqual((layered["rows"]["core"], layered["rows"]["service"], layered["rows"]["portal"]), (4, 5, 0))
        self.assertEqual(layered["rows_passing"]["service"], 0)
        self.assertEqual(layered["feasible_pairs"], 39)
        self.assertEqual(layered["infeasible_pairs"], 0)
        self.assertEqual(layered["pairs"]["portal"], 0)
        self.assertLessEqual(layered["pairs"]["service"], layered["feasible_pairs"])


WITHHELD_SUITE = """*** Test Cases ***
A case that passes
    No Operation
A case that fails with a token in its message
    Fail    request refused for token %s and secret %s

"""


@needs_robot
class WithheldSummaryTests(unittest.TestCase):
    SECRET = "Zk4qW8vR2pL6nT1x"

    def run_shard(self, base, suite_text):
        suite = base / "shard.robot"
        suite.write_text(suite_text)
        lane = base / "results" / "robot" / "browser"
        lane.mkdir(parents=True)
        subprocess.run([sys.executable, "-m", "robot", "--output", str(lane / "output.xml"), "--log", "NONE",
                        "--report", "NONE", "--console", "none", str(suite)], check=False)  # fmt: skip
        scanned = base / "upload" / "robot" / "browser"
        scanned.mkdir(parents=True)
        shutil.copy(lane / "output.xml", scanned / "output.xml")
        return base / "results", base / "upload"

    def test_a_withheld_report_leaves_a_scrubbed_case_summary(self):
        from scripts.e2e import withheld_summary
        from scripts.e2e.robot.battery.coverage import scan_artifacts

        with tempfile.TemporaryDirectory() as directory, \
                mock.patch.dict(os.environ, {"ROBOT_PROBE_SECRET": self.SECRET}):  # fmt: skip
            base = Path(directory)
            results, upload = self.run_shard(base, WITHHELD_SUITE % (SYNTHETIC_JWT, self.SECRET))
            self.assertIn(("output.xml", "JSON web token"),
                          [(p.name, rule) for p, rule in scan_artifacts.findings(upload, {})])  # fmt: skip
            out = base / "withheld"
            self.assertEqual(withheld_summary.write("browser-admin-event", results, upload, out), 0)
            report = json.loads((out / "withheld.json").read_text())
            text = (out / "withheld.json").read_text() + (out / "withheld.md").read_text()
        self.assertIn({"file": "robot/browser/output.xml", "rule": "JSON web token"}, report["findings"])
        self.assertEqual([(c["case"], c["status"]) for c in report["cases"]],
                         [("A case that passes", "PASS"), ("A case that fails with a token in its message", "FAIL")])
        self.assertIn("request refused for token <redacted token> and secret <redacted>", report["cases"][1]["reason"])
        for segment in SYNTHETIC_JWT.split("."):
            self.assertEqual(fragments_left(text, segment), [])
        self.assertEqual(fragments_left(text, self.SECRET), [])

    def test_a_summary_the_scanner_still_refuses_keeps_only_the_counts(self):
        from scripts.e2e import withheld_summary

        named = f"*** Test Cases ***\nCase {SYNTHETIC_JWT}\n    No Operation\n"
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            results, upload = self.run_shard(base, named)
            out = base / "withheld"
            self.assertEqual(withheld_summary.write("stack-tally", results, upload, out), 2)
            report = json.loads((out / "withheld.json").read_text())
        self.assertNotIn("cases", report)
        self.assertEqual(report["counts"], [{"lane": "browser", "status": "PASS", "cases": 1}])

    def test_the_combined_rebot_output_is_never_counted_again(self):
        from scripts.e2e import withheld_summary
        from scripts.e2e.robot.battery.coverage import coverage

        self.assertEqual(withheld_summary.lanes(), ("core", "plurality", "stack", "browser"))
        self.assertLessEqual(set(coverage.LANES), set(withheld_summary.lanes()))
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            results, upload = self.run_shard(base, WITHHELD_SUITE % (SYNTHETIC_JWT, self.SECRET))
            combined = results / "robot" / "combined"
            combined.mkdir()
            shutil.copy(results / "robot" / "browser" / "output.xml", combined / "output.xml")
            stray = results / "robot" / "stray"
            stray.mkdir()
            (stray / "output.xml").write_text("<robot><suite")
            ran, unreadable = withheld_summary.cases(results)
            self.assertEqual([(c["lane"], c["case"]) for c in ran],
                             [("browser", "A case that passes"),
                              ("browser", "A case that fails with a token in its message")])  # fmt: skip
            self.assertEqual(unreadable, [])
            expected = [{"lane": "browser", "status": "FAIL", "cases": 1},
                        {"lane": "browser", "status": "PASS", "cases": 1}]  # fmt: skip
            for level in (0, 2):
                report = withheld_summary.summary("browser-portal-layout", results, upload, level)
                self.assertEqual(report["counts"], expected)
                self.assertEqual(len(report.get("cases", ran)), 2)
            (results / "robot" / "browser" / "output.xml").write_text("<robot><suite")
            self.assertEqual(withheld_summary.cases(results), ([], ["browser"]))

    def test_the_coverage_job_names_a_withheld_shard_and_its_rule(self):
        from scripts.e2e.robot.battery.coverage import coverage

        with tempfile.TemporaryDirectory() as directory:
            shards = Path(directory) / "shards"
            artifact = shards / "robot-x-browser-admin-event"
            artifact.mkdir(parents=True)
            (artifact / "withheld.json").write_text(json.dumps(
                {"findings": [{"file": "coverage/coverage.json", "rule": "JSON web token"}]}))
            arguments = ["--report-dir", str(Path(directory) / "out"), "--require-lanes", "browser",
                         "--shards-dir", str(shards), "--shard-prefix", "robot-x-",
                         "--expect-shard", "browser-admin-event=browser"]  # fmt: skip
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(coverage.main(["--strict", *arguments]), 1)
            failures = json.loads((Path(directory) / "out" / "coverage.json").read_text())["failures"]
        self.assertIn("Shard browser-admin-event: the publication scan withheld its report (JSON web token in "
                      "coverage/coverage.json); its artifact holds only withheld.md and withheld.json", failures)
        self.assertFalse(any(f.startswith("Shard browser-admin-event, lane") for f in failures))

    def test_the_workflow_uploads_the_summary_under_the_shard_name_only_after_a_refusal(self):
        workflow = (fixtures.ROOT / ".github/workflows/robot-election.yml").read_text()
        summary = workflow.index("- name: Summarize a withheld report")
        upload = workflow.index("- name: Upload the summary of a withheld report")
        self.assertIn("if: always() && steps.collect.outcome == 'failure'", workflow[summary:upload])
        self.assertIn("if: always() && steps.withheld.outcome == 'success'", workflow[upload:upload + 300])
        self.assertIn("name: robot-election-shard-${{ matrix.shard }}", workflow[upload:upload + 400])
        self.assertIn("path: ${{ runner.temp }}/robot-withheld/", workflow[upload:upload + 400])


@needs_robot
class SeveralElectionsTests(unittest.TestCase):
    def test_the_election_is_only_defined_for_a_single_election_event(self):
        from scripts.e2e.robot.battery.common.BatteryElection import BatteryElection

        library = BatteryElection()
        library.elections = [{"id": "first", "external_id": "council-a"}]
        self.assertEqual(library.election, "first")
        library.elections.append({"id": "second", "external_id": "council-b"})
        with self.assertRaisesRegex(AssertionError, "2 elections"):
            library.election

    def test_an_import_refusal_keeps_the_reason_lines_and_drops_the_backtrace(self):
        from scripts.e2e.journeys.diagnostics import error_head as _error_messages

        output = (
            "Importing the election event\n"
            "Error! Failed to create election event: Error checking import: Invalid slate configuration:\n"
            "- election e1: sequent.slates.slates[1].members: candidate 'c1' is in slates 'blue' and 'green'\n"
            "\n"
            "Stack backtrace:\n"
            "   0: anyhow::error::<impl core::convert::From<E> for anyhow::Error>::from\n"
            "             at /rust/src/backtrace.rs:12:5\n"
            "   1: windmill::services::import::import_election_event::validate_imported_slates\n"
        )
        self.assertEqual(_error_messages(output), [
            "Error! Failed to create election event: Error checking import: Invalid slate configuration:",
            "- election e1: sequent.slates.slates[1].members: candidate 'c1' is in slates 'blue' and 'green'",
        ])  # fmt: skip
        self.assertEqual(_error_messages("Importing\nDone"), [])
        self.assertEqual(_error_messages("Error: refused\n\nCaused by:\n    0: bad key\nlater\n\nnext command"),
                         ["Error: refused", "Caused by:", "    0: bad key", "later"])  # fmt: skip
        self.assertEqual(_error_messages("Error: refused\n\nnext command\n"), ["Error: refused"])

    def test_the_lines_an_import_refusal_logs_are_redacted(self):
        from scripts.e2e.robot.battery.common import BatteryElection as module

        library = module.BatteryElection()
        library.client = mock.Mock(TENANT_ID="tenant")
        task = {"created_at": "2026-01-01T00:00:00Z", "logs": [{"log_text": f"Error: bad {SYNTHETIC_JWT}"}]}
        output = f"Error! import failed with {SYNTHETIC_SECRET}\n"
        logged = []
        with mock.patch.dict(os.environ, {"ROBOT_PROBE_PASSWORD": SYNTHETIC_SECRET}), \
                mock.patch.object(library, "_runtime"), \
                mock.patch.object(library, "_import", return_value=(1, output)), \
                mock.patch.object(library, "_tasks", side_effect=[[], [task]]), \
                mock.patch.object(module.logger, "info", side_effect=logged.append):  # fmt: skip
            library.import_refused()
        text = "\n".join(logged + [library.last_outcome.message])
        self.assertIn("import failed with <redacted>", text)
        self.assertIn("Error: bad <redacted token>", text)
        self.assertEqual(fragments_left(text, SYNTHETIC_SECRET), [])
        for segment in SYNTHETIC_JWT.split("."):
            self.assertEqual(fragments_left(text, segment), [])

    def test_an_import_refusal_matches_display_and_debug_formatted_reasons(self):
        from scripts.e2e.robot.battery.common.BatteryElection import BatteryElection, Outcome

        library = BatteryElection()
        reason = 'invalid type: string "robot-sometimes", expected a boolean'
        for line in (
            f"Error: Error processing election event document: {reason}",
            'Error checking import: Error("invalid type: string \\"robot-sometimes\\", expected a boolean")',
        ):
            library.last_outcome = Outcome("Import", False, "import-refused", line)
            library.import_refusal_reports(reason)
        library.last_outcome = Outcome("Import", False, "import-refused", "Error: task failed")
        with self.assertRaisesRegex(AssertionError, "does not report"):
            library.import_refusal_reports(reason)

    def test_the_census_authorizes_every_election(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "census.csv"
            fixtures.write_census(path, "pair", 1, "council-a|council-b")
            (row,) = csv.DictReader(path.open())
        self.assertEqual(row["authorized-election-ids"], "council-a|council-b")
