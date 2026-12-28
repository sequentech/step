# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Publication scopes preserve the complete release and isolate authoring builds."""

import json
from pathlib import Path
import subprocess
import sys
import unittest

import yaml

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / ".github/scripts/build_image_matrix.py"


class BuildImageMatrixTests(unittest.TestCase):
    def select(self, scope):
        return subprocess.run(
            [sys.executable, str(SCRIPT), scope], capture_output=True, text=True
        )

    def test_authoring_contains_only_two_apps_and_their_contexts(self):
        result = self.select("authoring")
        self.assertEqual(result.returncode, 0, result.stderr)
        rows = json.loads(result.stdout)["include"]
        self.assertEqual(
            [row["service"] for row in rows],
            ["election-architect", "delivery-orchestrator"],
        )
        self.assertIn("election_config_wasm=", rows[0]["build_contexts"])
        self.assertIn("guide_source=", rows[1]["build_contexts"])

    def test_all_preserves_release_services(self):
        result = self.select("all")
        self.assertEqual(result.returncode, 0, result.stderr)
        rows = json.loads(result.stdout)["include"]
        self.assertEqual(
            {row["service"] for row in rows},
            {"keycloak", "voting-portal", "admin-portal", "ballot-verifier",
             "results-portal", "harvest", "b4v6", "trustee", "windmill",
             "hasura", "loadtesting", "election-architect", "delivery-orchestrator",
             "monitoring-renderer", "messaging-webhooks", "s3-defaults"},
        )
        self.assertEqual(len(rows), 16)

    def test_monitoring_and_webhooks_use_their_production_build_contexts(self):
        result = self.select("all")
        self.assertEqual(result.returncode, 0, result.stderr)
        rows = {row["service"]: row for row in json.loads(result.stdout)["include"]}
        for service, context, dockerfile in (
            ("monitoring-renderer", "packages/monitoring-renderer",
             "packages/monitoring-renderer/Dockerfile"),
            ("messaging-webhooks", "packages",
             "packages/messaging-webhooks/Dockerfile.prod"),
        ):
            with self.subTest(service=service):
                self.assertIn(service, rows)
                self.assertEqual(rows[service]["context"], context)
                self.assertEqual(rows[service]["file"], dockerfile)
                self.assertTrue((ROOT / context).is_dir())
                self.assertTrue((ROOT / dockerfile).is_file())

    def test_s3_defaults_builds_from_its_package(self):
        result = self.select("all")
        self.assertEqual(result.returncode, 0, result.stderr)
        rows = {row["service"]: row for row in json.loads(result.stdout)["include"]}
        self.assertEqual(rows["s3-defaults"]["context"], "packages/s3-defaults")
        self.assertTrue((ROOT / rows["s3-defaults"]["file"]).is_file())

    def test_root_ecr_marks_only_images_with_a_root_account_repository(self):
        # Repositories in gitops iac/live/prod-root/aws/eu-west-1/ecr. A push
        # to a repository that doesn't exist fails the image's build.
        result = self.select("all")
        self.assertEqual(result.returncode, 0, result.stderr)
        rows = json.loads(result.stdout)["include"]
        self.assertEqual(
            {row["service"] for row in rows if row.get("root_ecr")},
            {"keycloak", "voting-portal", "admin-portal", "ballot-verifier",
             "results-portal", "harvest", "windmill", "hasura", "loadtesting",
             "monitoring-renderer", "messaging-webhooks", "b4v6", "trustee",
             "election-architect", "delivery-orchestrator", "s3-defaults"},
        )

    def test_only_release_pushes_to_the_root_account(self):
        callers = {
            "release.yml": "build-and-push",
            "pr_build.yml": "build-and-push",
            "publish_release.yml": "build-and-push",
        }
        for name, job_id in callers.items():
            with self.subTest(workflow=name):
                workflow = yaml.safe_load((ROOT / ".github/workflows" / name).read_text())
                job = workflow["jobs"][job_id]
                self.assertEqual(job["uses"], "./.github/workflows/reusable_build_push.yml")
                self.assertEqual(job["with"].get("push_root", False), name == "release.yml")

    def test_pushes_go_to_the_primary_registries_only(self):
        # One primary per registry (meta#14855); replication or a remote
        # repository copies to every other region.
        workflow = yaml.safe_load(
            (ROOT / ".github/workflows/reusable_build_push.yml").read_text()
        )
        steps = {
            step["name"]: step for step in workflow["jobs"]["build-and-push"]["steps"]
        }
        credentials = steps["Configure AWS credentials (root account)"]
        self.assertEqual(
            credentials["with"]["aws-region"],
            "eu-west-1",
        )
        login = steps["Login to Amazon ECR (root account)"]
        self.assertEqual(login["id"], "root-ecr")
        gate = "inputs.push && inputs.push_root && matrix.root_ecr"
        self.assertEqual(credentials["if"], gate)
        self.assertEqual(login["if"], gate)
        push = steps["Push to ECR and Artifact Registry"]
        self.assertEqual(
            push["env"]["ROOT_ECR_REGISTRY"],
            "${{ inputs.push_root && matrix.root_ecr && steps.root-ecr.outputs.registry || '' }}",
        )
        self.assertEqual(
            push["env"]["ECR_REGISTRY"], "${{ vars.AWS_ECR_REGISTRY_GLOBALDOT }}"
        )
        self.assertEqual(
            steps["Configure AWS credentials"]["with"]["aws-region"], "eu-west-1"
        )
        self.assertIn(
            '--immutable "$prod:$TAG" "$prod_regional:$TAG"', push["run"]
        )
        self.assertIn(
            'prod="docker://europe-docker.pkg.dev/sequent-production/sequent/$SERVICE"',
            push["run"],
        )
        # Until prod7-use1 and prod9-euw1 pull from the europe/us registries and
        # their rollback window is over, us-east1 keeps getting every release
        # (meta#14855), so reverting the move never points at a missing image.
        self.assertIn(
            'prod_regional="docker://us-east1-docker.pkg.dev/sequent-production/sequent/$SERVICE"',
            push["run"],
        )
        self.assertIn(
            "europe-west4-docker.pkg.dev/sequentech-dev/sequent/", push["run"]
        )
        for copy in ("us-docker.pkg.dev",
                     "europe-west1-docker.pkg.dev", "ca-central-1", "ca-west-1",
                     "us-east-1"):
            self.assertNotIn(copy, push["run"])
        registries = {
            step["with"]["registry"]
            for step in steps.values()
            if step.get("uses", "").startswith("docker/login-action")
        }
        self.assertEqual(
            registries,
            {"docker.io", "europe-docker.pkg.dev", "us-east1-docker.pkg.dev",
             "europe-west4-docker.pkg.dev"},
        )

    def test_architect_scope_excludes_delivery(self):
        result = self.select("architect")
        self.assertEqual(result.returncode, 0, result.stderr)
        rows = json.loads(result.stdout)["include"]
        self.assertEqual([row["service"] for row in rows], ["election-architect"])
        self.assertIn("election_config_wasm=", rows[0]["build_contexts"])

    def test_unknown_scope_fails_before_a_build_matrix_is_emitted(self):
        for scope in ("", "delivery", "all,authoring", "$(touch /tmp/untrusted)"):
            with self.subTest(scope=scope):
                result = self.select(scope)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(result.stdout, "")

    def test_manual_publication_forwards_inputs_without_deploying(self):
        workflow = yaml.safe_load((ROOT / ".github/workflows/pr_build.yml").read_text())
        self.assertEqual(set(workflow["jobs"]), {"build-and-push"})
        job = workflow["jobs"]["build-and-push"]
        self.assertEqual(job["uses"], "./.github/workflows/reusable_build_push.yml")
        self.assertEqual(job["with"], {
            "push": "${{ inputs.push }}",
            "tag": "${{ inputs.tag }}",
            "scope": "${{ inputs.scope }}",
        })

    def test_planner_has_no_release_credentials_and_build_keeps_environment(self):
        workflow = yaml.safe_load((ROOT / ".github/workflows/reusable_build_push.yml").read_text())
        planner = workflow["jobs"]["plan"]
        self.assertNotIn("secrets.", json.dumps(planner))
        build = workflow["jobs"]["build-and-push"]
        self.assertEqual(build["environment"], "release")
        self.assertEqual(build["needs"], "plan")
        self.assertEqual(build["strategy"]["matrix"], "${{ fromJSON(needs.plan.outputs.matrix) }}")


if __name__ == "__main__":
    unittest.main()
