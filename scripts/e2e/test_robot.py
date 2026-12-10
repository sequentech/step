# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

import csv
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from scripts.e2e.journeys import fixtures


class CouncilFixtureTests(unittest.TestCase):
    def test_candidate_area_and_contest_links(self):
        doc = fixtures.election_event("http://localhost:3000", "sample")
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


class StackIsolationTests(unittest.TestCase):
    def test_services_own_their_data_and_publish_no_host_ports(self):
        root = fixtures.ROOT
        with tempfile.TemporaryDirectory() as directory:
            env = {
                **os.environ,
                "STEP_E2E_BIN_DIR": directory,
                "STEP_E2E_OUTPUT_DIR": directory,
            }
            result = subprocess.check_output(
                [
                    "docker",
                    "compose",
                    "-p",
                    "robot-fixture-test",
                    "--env-file",
                    ".devcontainer/.env.development",
                    "--profile",
                    "full",
                    "--profile",
                    "e2e",
                    "-f",
                    ".devcontainer/docker-compose.yml",
                    "-f",
                    ".devcontainer/docker-compose-robot.yml",
                    "config",
                    "--format",
                    "json",
                ],
                cwd=root,
                env=env,
            )
        model = json.loads(result)
        services = model["services"]
        self.assertEqual(
            services["beat"]["depends_on"]["rabbitmq"]["condition"], "service_healthy"
        )
        pending = [
            "harvest",
            "windmill",
            "beat",
            "graphql-engine",
            "keycloak",
            "trustee1",
            "trustee2",
            "driver",
        ]
        visited = set()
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
                    if mount["type"] == "bind" and (name, mount["target"]) != (
                        "driver",
                        "/out",
                    ):
                        self.assertTrue(mount.get("read_only"), mount["target"])
                    if mount["type"] == "volume":
                        actual = model["volumes"][mount["source"]]
                        self.assertFalse(actual.get("external"))
                        self.assertTrue(
                            actual["name"].startswith("robot-fixture-test_")
                        )
            pending.extend(service.get("depends_on", {}))
        self.assertTrue(
            {"immudb", "immudb-init", "rabbitmq", "b3", "postgres-b3", "postgres"}
            <= visited
        )
