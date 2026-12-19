# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""scripts/e2e/sample-memory.sh with a fake Docker, /proc and cgroup tree."""

import os
import signal
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts/e2e/sample-memory.sh"

# docker inspect answers from STATE/<container>.pid and STATE/<container>.limit;
# docker events prints STATE/events as it grows; docker stats a fixed usage
# against the host's 62.5 GiB, as Docker shows a container without a limit.
FAKE_DOCKER = r"""#!/usr/bin/env bash
state=$FAKE_STATE
case $1 in
    inspect)
        format=$3 container=$4
        case $format in
            *State.Pid*) cat "$state/$container.pid" 2> /dev/null || echo 0 ;;
            *HostConfig.Memory*) cat "$state/$container.limit" 2> /dev/null || echo 0 ;;
        esac ;;
    events)
        exec tail -n +1 -F "$state/events" 2> /dev/null ;;
    stats)
        echo "300MiB / 62.5GiB" ;;
esac
"""


class SampleMemory(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="sample-memory-test-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.state = self.root / "state"
        self.state.mkdir()
        (self.state / "events").touch()
        self.docker = self.root / "docker"
        self.docker.write_text(FAKE_DOCKER)
        self.docker.chmod(0o755)
        self.proc = self.root / "proc"
        self.cgroup = self.root / "cgroup"
        self.output = self.root / "out/memory.tsv"

    def container(self, name, pid=None, limit=0):
        (self.state / f"{name}.limit").write_text(f"{limit}\n")
        if pid is None:
            return
        (self.state / f"{name}.pid").write_text(f"{pid}\n")
        (self.proc / str(pid)).mkdir(parents=True)
        (self.proc / str(pid) / "cgroup").write_text(f"0::/{name}.scope\n")
        self.cgroup_files(name, current=0, inactive=0, kills=0)

    def cgroup_files(self, name, current, inactive, kills, cpu=None):
        directory = self.cgroup / f"{name}.scope"
        directory.mkdir(parents=True, exist_ok=True)
        if cpu is not None:
            (directory / "cpu.stat").write_text(f"usage_usec {cpu}\nuser_usec 1\n")
        (directory / "memory.stat").write_text(f"anon 1\ninactive_file {inactive}\n")
        (directory / "memory.events").write_text(f"low 0\noom 0\noom_kill {kills}\n")
        # memory.current last: the sampler reads the files once it is there.
        (directory / "memory.current").write_text(f"{current}\n")

    def start(self, *pairs):
        process = subprocess.Popen(
            ["bash", str(SCRIPT), str(self.output), "0.05", *pairs],
            env={**os.environ, "DOCKER": str(self.docker), "FAKE_STATE": str(self.state),
                 "SAMPLE_MEMORY_PROC": str(self.proc), "SAMPLE_MEMORY_CGROUP": str(self.cgroup),
                 "TMPDIR": str(self.root)},
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True,
        )  # fmt: skip

        def stop():
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=30)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()

        self.addCleanup(stop)
        return process

    def lines(self):
        if not self.output.exists():
            return []
        return [line.split("\t") for line in self.output.read_text().splitlines()]

    def until(self, condition, what):
        """Waits for the sampler's output to satisfy `condition`, with no fixed delay."""
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            found = condition(self.lines())
            if found:
                return found
            time.sleep(0.02)
        self.fail(f"{what}; the samples were {self.lines()}")

    def last(self, service, condition=lambda fields: True):
        def find(lines):
            for fields in reversed(lines):
                if len(fields) == 6 and fields[1] == service and condition(fields):
                    return fields
            return None

        return find

    def test_the_services_and_their_limits_come_first(self):
        self.container("windmill", pid=4100, limit=2684354560)
        self.container("keycloak", limit=0)
        self.start("windmill=windmill", "keycloak=keycloak")
        self.until(self.last("windmill"), "no sample of windmill")
        self.assertEqual(self.lines()[:3], [["#", "interval", "0.05"],
                                            ["#", "service", "windmill", "2684354560"],
                                            ["#", "service", "keycloak", "0"]])  # fmt: skip

    def test_a_restarted_cgroup_keeps_the_kills_counted_before(self):
        self.container("windmill", pid=4100, limit=2684354560)
        self.cgroup_files("windmill", current=1000, inactive=100, kills=2)
        self.start("windmill=windmill")
        sample = self.until(self.last("windmill", lambda f: f[4] == "2"), "the two kills were not counted")
        self.assertEqual(sample[2:4], ["900", "2684354560"])
        # The container restarts: a new cgroup at the same path counts from 0.
        self.cgroup_files("windmill", current=500, inactive=0, kills=0)
        self.until(self.last("windmill", lambda f: f[2] == "500"), "the restarted cgroup was not read")
        self.assertEqual(self.until(self.last("windmill", lambda f: f[2] == "500"), "")[4], "2")
        # It is killed again.
        self.cgroup_files("windmill", current=600, inactive=0, kills=1)
        self.until(self.last("windmill", lambda f: f[4] == "3"), "the third kill was not counted")

    def test_a_kill_and_a_restart_between_two_samples_count_through_dockers_events(self):
        self.container("trustee1", pid=4200, limit=805306368)
        self.cgroup_files("trustee1", current=1000, inactive=0, kills=0)
        self.start("trustee1=trustee1")
        self.until(self.last("trustee1"), "no sample of trustee1")
        # The cgroup never showed the kill: only Docker's event did.
        with (self.state / "events").open("a") as events:
            events.write("trustee1\n")
        self.until(self.last("trustee1", lambda f: f[4] == "1"), "the evented kill was not counted")

    def test_each_sample_carries_the_cgroups_cpu_time(self):
        """Review round 5: the driver waits for the stack to go idle before it calibrates."""
        self.container("windmill", pid=4100, limit=2684354560)
        self.cgroup_files("windmill", current=1000, inactive=0, kills=0, cpu=123456)
        self.start("windmill=windmill")
        self.until(self.last("windmill", lambda f: f[5] == "123456"), "no CPU time of windmill")
        self.cgroup_files("windmill", current=1000, inactive=0, kills=0, cpu=223456)
        self.until(self.last("windmill", lambda f: f[5] == "223456"), "the CPU time did not grow")
        # Without cpu.stat the CPU time is unknown.
        (self.cgroup / "windmill.scope" / "cpu.stat").unlink()
        self.until(self.last("windmill", lambda f: f[5] == "-"), "a missing cpu.stat was not -")

    def test_every_other_container_is_sampled_for_its_cpu_and_a_missing_one_is_named(self):
        """Review round 6: the idle check read only the limited services, and a required
        service down when the sampler started was neither sampled nor named."""
        self.container("windmill", pid=4100, limit=2684354560)
        self.container("graphql-engine", pid=4300)
        self.cgroup_files("graphql-engine", current=1, inactive=0, kills=0, cpu=5000)
        self.container("minio", limit=0)
        self.start("windmill=windmill", "keycloak=", "--", "graphql-engine=graphql-engine", "minio=minio")

        def cpu(service, value):
            def find(lines):
                return any(f[1:] == [service, "cpu", value]
                           for f in lines if len(f) == 4)
            return find

        self.until(cpu("graphql-engine", "5000"), "no CPU sample of graphql-engine")
        self.until(cpu("minio", "-"), "minio's unknown CPU was not -")
        headers = [line for line in self.lines() if line[0] == "#"]
        self.assertEqual(headers, [["#", "interval", "0.05"],
                                   ["#", "service", "windmill", "2684354560"],
                                   ["#", "unsampled", "keycloak"],
                                   ["#", "idle", "graphql-engine"],
                                   ["#", "idle", "minio"]])  # fmt: skip
        # A CPU-only service writes no memory line, and keycloak none at all.
        self.until(self.last("windmill"), "no sample of windmill")
        services = {fields[1] for fields in self.lines() if len(fields) == 6}
        self.assertEqual(services, {"windmill"})

    def test_docker_stats_never_gives_the_hosts_memory_as_the_limit(self):
        self.container("keycloak", limit=0)
        self.container("harvest", limit=536870912)
        self.start("keycloak=keycloak", "harvest=harvest")
        keycloak = self.until(self.last("keycloak"), "no sample of keycloak")
        self.assertEqual(keycloak[2:], [str(300 * 1024 * 1024), "0", "0", "-"])
        harvest = self.until(self.last("harvest"), "no sample of harvest")
        self.assertEqual(harvest[3], "536870912")


if __name__ == "__main__":
    unittest.main()
