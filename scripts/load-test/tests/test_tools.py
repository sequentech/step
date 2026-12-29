# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
import copy
import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
import unittest.mock
import urllib.parse
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
TOOLS = HERE.parent
sys.path.insert(0, str(TOOLS))
import report  # noqa: E402

STEP = {
    "mode": "run-saml", "batch": 0, "concurrency": 400, "ramp": 30, "fraction": 1.0,
    "started_at": "2026-01-31T17:00:00.000Z", "elapsed_seconds": 300.0, "planned": 1000, "cast": 1000, "failed": 0,
    "already_voted": 0, "logged_in": 0, "errors": {}, "interrupted": False, "new_pct": 60.0,
    "full_load_per_second": 100.0, "full_load_seconds": 200.0, "average_per_second": 90.0, "client_host_cpu_pct": 20,
    "client_cpus": 8, "client_version": "abc", "journey_ms": {"p50": 1, "p95": 2}, "login_ms": {"p50": 1, "p95": 2},
    "status_ms": {"p50": 1, "p95": 2}, "cast_ms": {"p50": 1, "p95": 2},
}
RUN = {"name": "old", "event": "event", "login": "saml", "areas": 10, "batch_size": 1000, "steps": [STEP],
       "cluster": {"keycloakx image": "keycloak:1"}, "database": "db.small", "sources": []}


def stub(folder, name, script):
    path = Path(folder) / name
    path.write_text(f"#!{sys.executable}\n{script}")
    path.chmod(0o755)


class Compare(unittest.TestCase):
    def setUp(self):
        self.new = copy.deepcopy({**RUN, "name": "new"})

    def text(self):
        return "\n".join(report.compare_lines(RUN, self.new))

    def test_equal_settings(self):
        self.new["steps"][0]["full_load_per_second"] = 150.0
        self.assertIn("Nothing in the recorded settings", self.text())
        self.assertIn("| 400 | 100 | 150 | +50% |", self.text())

    def test_differing_settings_come_first(self):
        self.new["database"] = "db.large"
        self.assertIn("- database: db.small → db.large", self.text())
        self.assertNotIn("can't be credited", self.text())
        self.new["cluster"]["keycloakx image"] = "keycloak:2"
        self.new["steps"][0]["new_pct"] = 100.0
        self.assertIn("- new voters: 60% → 100% at 400 in flight", self.text())
        self.assertIn("3 settings differ", self.text())

    def test_settings_nobody_recorded_are_named(self):
        self.new["database"] = None
        with unittest.mock.patch.dict(RUN, database=None):
            self.assertIn("Not recorded in either run, so check by hand: database.", self.text())

    def test_unreliable_steps_are_named(self):
        self.new["steps"][0].update(full_load_seconds=20.0, pods={"keycloak": {"start": 2, "end": 8, "max": 13}})
        self.assertIn("new, 400 in flight: only 20 s at full load; keycloak was still scaling up", self.text())

    def test_runs_without_a_common_step(self):
        self.new["steps"][0]["concurrency"] = 800
        self.assertIn("no number to compare", self.text())


class Database(unittest.TestCase):
    def test_busiest_minute_of_the_step(self):
        minutes = [f"2026-01-31T17:0{n}:00+00:00" for n in range(4)]
        rds = {"MetricDataResults": [{"Id": "cpu", "Timestamps": minutes, "Values": [10.0, 80.0, 40.0, 99.0]}]}
        step = {"full_load_per_second": 400.0}
        report.add_database(step, rds, report.epoch(minutes[1]), report.epoch(minutes[2]))
        self.assertEqual((step["db_cpu_pct"], step["db_cpu_per_vote"]), (80.0, 0.2))

    def test_export(self):
        with tempfile.TemporaryDirectory() as folder:
            stub(folder, "aws", """import json, sys
if "describe-db-instances" in sys.argv:
    print(json.dumps({"class": "db.large", "status": "available", "pending": {}}))
else:
    queries = json.loads(sys.argv[sys.argv.index("--metric-data-queries") + 1])
    print(json.dumps({"MetricDataResults": [
        {"Id": q["Id"], "Timestamps": ["2026-01-31T17:00:00+00:00"], "Values": [1.0]} for q in queries]}))
""")
            done = subprocess.run(
                [sys.executable, TOOLS / "rds.py", "--instance", "db", "--from", "2026-01-31T17:00Z", "--to",
                 "2026-01-31T17:40Z", "--label", "run-1", "--out", folder],
                env={**os.environ, "PATH": folder}, capture_output=True, text=True)
            self.assertEqual(done.returncode, 0, done.stderr)
            data = json.loads((Path(folder) / "20260131-170000-run-1-rds.json").read_text())
            self.assertEqual((data["instance"]["class"], len(data["MetricDataResults"])), ("db.large", 12))


class Preflight(unittest.TestCase):
    def run_preflight(self, pods, queue=0, used=10):
        class Prometheus(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_GET(self):
                query = urllib.parse.unquote_plus(self.path)
                name, value = ("queue", queue) if "rabbitmq" in query else \
                    ("persistentvolumeclaim", used if "used_bytes" in query else 100)
                body = json.dumps({"status": "success", "data": {"result": [
                    {"metric": {name: "electoral_log"}, "value": [0, str(value)]}]}}).encode()
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        server = HTTPServer(("127.0.0.1", 0), Prometheus)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "pods.json").write_text(json.dumps({"items": pods}))
            stub(folder, "kubectl", f"""import sys
print(open({str(Path(folder) / 'pods.json')!r}).read() if "pods" in sys.argv else '{{"items": []}}')
""")
            done = subprocess.run([sys.executable, TOOLS / "k8smon.py", "preflight", "-n", "apps", "--prometheus",
                                   f"http://127.0.0.1:{server.server_port}"],
                                  env={**os.environ, "PATH": folder}, capture_output=True, text=True)
        self.assertEqual(done.stderr, "")
        return done.returncode, done.stdout

    @staticmethod
    def pod(name, image="keycloak:1", ready=True, last=None):
        return {"metadata": {"name": name, "ownerReferences": [{"kind": "StatefulSet", "name": "keycloakx"}]},
                "spec": {"containers": [{"name": "keycloak", "image": image}]},
                "status": {"phase": "Running", "containerStatuses": [{"lastState": last or {}}],
                           "conditions": [{"type": "Ready", "status": str(ready), "lastTransitionTime": "x"}]}}

    def test_ready(self):
        code, text = self.run_preflight([self.pod("keycloakx-0"), self.pod("keycloakx-1")])
        self.assertEqual(code, 0, text)
        self.assertIn("2/2 ready", text)

    def test_what_needs_a_look(self):
        oom = {"terminated": {"reason": "OOMKilled", "finishedAt": "2026-01-31T03:00:00Z"}}
        cases = {
            "1 not ready": ([self.pod("keycloakx-0", ready=False)], {}),
            "different images": ([self.pod("keycloakx-0"), self.pod("keycloakx-1", "keycloak:2")], {}),
            "OOMKilled: keycloakx-0 at 2026-01-31T03:00:00Z": ([self.pod("keycloakx-0", last=oom)], {}),
            "5000 messages": ([self.pod("keycloakx-0")], {"queue": 5000}),
            "(90%)": ([self.pod("keycloakx-0")], {"used": 90}),
        }
        for expected, (pods, state) in cases.items():
            with self.subTest(expected):
                code, text = self.run_preflight(pods, **state)
                self.assertEqual(code, 1, text)
                self.assertIn(expected, text)


class Runner(unittest.TestCase):
    """run.sh with a python3 that only writes down its arguments."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.calls = self.folder / "calls"
        stub(folder.name, "python3", f"""import sys
open({str(self.calls)!r}, "a").write(" ".join(sys.argv[1:]) + "\\n")
sys.exit(1 if "-c 800" in " ".join(sys.argv) else 0)
""")
        settings = (TOOLS / "environments/example.env").read_text()
        self.env = self.folder / "test.env"
        self.env.write_text(settings.replace("KEYCLOAK_ADMIN_PASSWORD=", "KEYCLOAK_ADMIN_PASSWORD=hunter2"))

    def run_step(self, *args, host="login.example.org"):
        done = subprocess.run([TOOLS / "run.sh", *args], capture_output=True, text=True, stdin=subprocess.DEVNULL,
                              env={"PATH": f"{self.folder}:{os.environ['PATH']}", "LOADTEST_ENV": str(self.env),
                                   "LOADTEST_CONFIRM_HOST": host, "LOAD_TEST_EVENTS": "/data"})
        calls = self.calls.read_text().replace(f"{TOOLS}/", "").splitlines() if self.calls.exists() else []
        return done, calls

    def test_standard_commands(self):
        confirm = "--confirm-host login.example.org"
        cluster = "-n my-apps --context my-cluster"
        expected = {
            ("seed", "r1"): "loadtest.py run-login saml --ballots my-event/ballots/r1 --batches all --fraction 0.4 "
                            f"-c 400 --ramp 30 --max-failed 50 {confirm}",
            ("warm", "r1"): "loadtest.py warm saml --ballots my-event/ballots/r1-smoke --batches 0 -c 30 --seconds 240 "
                            + confirm,
            ("check",): f"k8smon.py preflight {cluster}",
            ("record", "r1"): f"k8smon.py record {cluster} --label r1 --out /data/my-event/k8s-metrics",
            ("rds", "r1", "2026-01-31T17:00Z", "2026-01-31T18:00Z"):
                "rds.py --instance my-database --region us-east-1 --profile default --from 2026-01-31T17:00Z "
                "--to 2026-01-31T18:00Z --label r1 --out /data/my-event/k8s-metrics",
            ("report", "r1", "--timeline"): "report.py show my-event/ballots/r1 --timeline",
            ("compare", "r1", "r2"): "report.py compare my-event/ballots/r1 my-event/ballots/r2",
        }
        for args, command in expected.items():
            with self.subTest(args=args):
                self.calls.unlink(missing_ok=True)
                done, calls = self.run_step(*args)
                self.assertEqual((done.returncode, calls), (0, [command]), done.stderr)

    def test_smoke_and_prepare(self):
        done, calls = self.run_step("smoke", "r1")
        self.assertEqual((done.returncode, len(calls)), (0, 2), done.stderr)
        self.assertIn("--name r1-smoke --namespace r1-smoke", calls[0])
        self.assertIn("--areas 30 --batches 1 --batch-size 30", calls[0])
        done, calls = self.run_step("prepare", "r2", "--from", "r1")
        self.assertIn("--batches 4 --batch-size 40000 --from-set my-event/ballots/r1", calls[2])
        self.assertNotIn("hunter2", done.stderr + "".join(calls))

    def test_vote_stops_at_a_failing_step(self):
        done, calls = self.run_step("vote", "r1")
        self.assertEqual([c.split("--batches ")[1][:8] for c in calls], ["0 -c 400", "1 -c 800"])
        self.assertIn("stopped at step 2 of 4", done.stderr)
        self.calls.unlink()
        done, calls = self.run_step("vote", "r1", "3")
        self.assertEqual((done.returncode, len(calls)), (0, 2), done.stderr)

    def test_nothing_is_sent_without_confirmation(self):
        for host in ("", "other.example.org"):
            for step in ("smoke", "prepare", "seed", "warm", "vote"):
                with self.subTest(step=step, host=host):
                    done, calls = self.run_step(step, "r1", host=host)
                    self.assertNotEqual(done.returncode, 0)
                    self.assertEqual(calls, [])

    def test_bad_arguments(self):
        for args in (("nope",), ("vote",), ("vote", "r1", "5"), ("vote", "../r1"), ("prepare", "r1", "--from"),
                     ("compare", "r1")):
            with self.subTest(args=args):
                done, calls = self.run_step(*args)
                self.assertEqual((done.returncode, calls), (2, []))


if __name__ == "__main__":
    unittest.main()
