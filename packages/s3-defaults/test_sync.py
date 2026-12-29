# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

import hashlib
import json
import os
import tempfile
import unittest
from pathlib import Path

import boto3
import sync
from moto import mock_aws

BUCKET = "sequent-test-bucket"
PUBLIC = f"{BUCKET}/public"
PRIVATE = f"{BUCKET}/election-event-documents"
STATE_KEY = "election-event-documents/defaults/.state.json"


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class Image:
    """A fake image directory: files plus their manifest."""

    def __init__(self, root: Path, version: str, files: dict, known: dict | None = None,
                 certs: bytes | None = b'{"keys": []}'):
        self.root = root
        entries = []
        for path, data in files.items():
            target, key = path.split("/", 1)
            dest = root / "files" / target / key
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(data)
            entries.append({
                "target": target,
                "key": key,
                "sha256": sha(data),
                "known_sha256": sorted({sha(data), *(known or {}).get(path, [])}),
            })
        manifest = {"step_version": version, "files": entries}
        if certs is not None:
            (root / "files" / "certs.json").write_bytes(certs)
            manifest["certs"] = "certs.json"
        (root / "manifest.json").write_text(json.dumps(manifest))


@mock_aws
class SyncTest(unittest.TestCase):
    def setUp(self):
        os.environ.update({"AWS_ACCESS_KEY_ID": "x", "AWS_SECRET_ACCESS_KEY": "x",
                           "AWS_DEFAULT_REGION": "us-east-1"})
        self.s3 = boto3.client("s3", region_name="us-east-1")
        self.s3.create_bucket(Bucket=BUCKET)
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.n = 0

    def image(self, version, files, **kw) -> Path:
        self.n += 1
        root = Path(self.tmp.name) / f"img{self.n}"
        Image(root, version, files, **kw)
        return root

    def run_sync(self, image: Path, force=()):
        config = sync.Config(public_target=PUBLIC, private_target=PRIVATE,
                             endpoint_url=None, force_paths=set(force))
        return sync.run(image, config, self.s3)

    def get(self, key):
        return self.s3.get_object(Bucket=BUCKET, Key=key)["Body"].read()

    def put(self, key, data):
        self.s3.put_object(Bucket=BUCKET, Key=key, Body=data)

    def state(self):
        return json.loads(self.get(STATE_KEY))

    def exists(self, key):
        return self.s3.list_objects_v2(Bucket=BUCKET, Prefix=key)["KeyCount"] > 0

    def test_empty_bucket_uploads_everything_and_writes_state(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1",
                                     "election-event-documents/defaults/keycloak/t.json": b"T1"})
        self.run_sync(img)
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A1")
        self.assertEqual(self.get("election-event-documents/defaults/keycloak/t.json"), b"T1")
        state = self.state()
        self.assertEqual(state["step_version"], "v10.0.1")
        self.assertEqual(state["files"]["public/public-assets/a.hbs"],
                         {"sha256": sha(b"A1"), "status": "managed"})

    def test_existing_env_without_state_replaces_old_defaults_and_keeps_edits(self):
        self.put("public/public-assets/a.hbs", b"A0")
        self.put("public/public-assets/b.hbs", b"edited by hand")
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1",
                                     "public/public-assets/b.hbs": b"B1"},
                         known={"public/public-assets/a.hbs": [sha(b"A0")],
                                "public/public-assets/b.hbs": [sha(b"B0")]})
        result = self.run_sync(img)
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A1")
        self.assertEqual(self.get("public/public-assets/b.hbs"), b"edited by hand")
        self.assertEqual(self.state()["files"]["public/public-assets/b.hbs"]["status"], "customized")
        self.assertEqual(result.customized, ["public/public-assets/b.hbs"])

    def test_upgrade_overwrites_managed_and_keeps_customized(self):
        self.run_sync(self.image("v10.0.0", {"public/public-assets/a.hbs": b"A0",
                                             "public/public-assets/b.hbs": b"B0"}))
        self.put("public/public-assets/b.hbs", b"edited by hand")
        self.run_sync(self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1",
                                             "public/public-assets/b.hbs": b"B1"}))
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A1")
        self.assertEqual(self.get("public/public-assets/b.hbs"), b"edited by hand")
        self.assertEqual(self.state()["step_version"], "v10.0.1")

    def test_customized_file_stays_customized_on_later_runs(self):
        self.put("public/public-assets/b.hbs", b"edited by hand")
        self.run_sync(self.image("v10.0.1", {"public/public-assets/b.hbs": b"B1"}))
        self.run_sync(self.image("v10.0.2", {"public/public-assets/b.hbs": b"B2"}))
        self.assertEqual(self.get("public/public-assets/b.hbs"), b"edited by hand")
        self.assertEqual(self.state()["files"]["public/public-assets/b.hbs"]["status"], "customized")

    def test_rollback_restores_older_files(self):
        self.run_sync(self.image("v10.0.0", {"public/public-assets/a.hbs": b"A0"}))
        self.run_sync(self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"}))
        self.run_sync(self.image("v10.0.0", {"public/public-assets/a.hbs": b"A0"}))
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A0")
        self.assertEqual(self.state()["step_version"], "v10.0.0")

    def test_dropped_file_deleted_only_if_managed_and_unchanged(self):
        self.run_sync(self.image("v10.0.0", {"public/public-assets/a.hbs": b"A0",
                                             "public/public-assets/old.hbs": b"O0",
                                             "public/public-assets/old2.hbs": b"P0"}))
        self.put("public/public-assets/old2.hbs", b"edited by hand")
        self.run_sync(self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"}))
        self.assertFalse(self.exists("public/public-assets/old.hbs"))
        self.assertEqual(self.get("public/public-assets/old2.hbs"), b"edited by hand")
        self.assertNotIn("public/public-assets/old.hbs", self.state()["files"])

    def test_same_version_is_a_no_op(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        self.run_sync(img)
        etag = self.s3.head_object(Bucket=BUCKET, Key=STATE_KEY)["ETag"]
        result = self.run_sync(img)
        self.assertTrue(result.up_to_date)
        self.assertEqual(self.s3.head_object(Bucket=BUCKET, Key=STATE_KEY)["ETag"], etag)

    def test_force_paths_replace_a_customized_file(self):
        self.put("public/public-assets/b.hbs", b"edited by hand")
        self.run_sync(self.image("v10.0.1", {"public/public-assets/b.hbs": b"B1"}),
                      force={"public/public-assets/b.hbs"})
        self.assertEqual(self.get("public/public-assets/b.hbs"), b"B1")
        self.assertEqual(self.state()["files"]["public/public-assets/b.hbs"]["status"], "managed")

    def test_lost_race_rereads_state_and_succeeds_when_already_applied(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        original = sync.write_state
        calls = []

        def racing_write(s3, target, state, etag):
            if not calls:
                calls.append(1)
                # Another pod writes the same version first.
                original(s3, target, state, etag)
                return original(s3, target, state, etag)
            return original(s3, target, state, etag)

        sync.write_state = racing_write
        self.addCleanup(setattr, sync, "write_state", original)
        result = self.run_sync(img)
        self.assertTrue(result.up_to_date)
        self.assertEqual(self.state()["step_version"], "v10.0.1")

    def test_lost_race_to_another_version_fails(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        original = sync.write_state

        def racing_write(s3, target, state, etag):
            other = dict(state, step_version="v10.0.2")
            original(s3, target, other, etag)
            return original(s3, target, state, etag)

        sync.write_state = racing_write
        self.addCleanup(setattr, sync, "write_state", original)
        with self.assertRaises(sync.SyncError):
            self.run_sync(img)

    def test_certs_json_created_only_if_missing_and_never_tracked(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        self.run_sync(img)
        self.assertEqual(self.get("public/certs.json"), b'{"keys": []}')
        self.put("public/certs.json", b'{"keys": ["real"]}')
        self.run_sync(self.image("v10.0.2", {"public/public-assets/a.hbs": b"A2"}))
        self.assertEqual(self.get("public/certs.json"), b'{"keys": ["real"]}')
        self.assertNotIn("public/certs.json", self.state()["files"])

    def test_v9_manifest_only_touches_public_assets(self):
        img = self.image("v9.0.5", {"public/public-assets/a.hbs": b"A9"})
        self.run_sync(img)
        self.assertFalse(self.exists("election-event-documents/defaults/keycloak/"))
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A9")

    def test_missing_bucket_raises(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        config = sync.Config(public_target="no-such-bucket/public", private_target="no-such-bucket/x",
                             endpoint_url=None, force_paths=set())
        with self.assertRaises(sync.SyncError):
            sync.run(img, config, self.s3)


class TargetParseTest(unittest.TestCase):
    def test_bucket_with_prefix(self):
        self.assertEqual(sync.parse_target("b/public"), ("b", "public/"))

    def test_bucket_only(self):
        self.assertEqual(sync.parse_target("public"), ("public", ""))

    def test_rejects_empty(self):
        with self.assertRaises(sync.SyncError):
            sync.parse_target(" ")


if __name__ == "__main__":
    unittest.main()
