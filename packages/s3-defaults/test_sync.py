# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

import contextlib
import datetime
import hashlib
import io
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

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

    def run_sync(self, image: Path, force=(), public=PUBLIC):
        config = sync.Config(public_target=public, private_target=PRIVATE,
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

    def test_restart_restores_a_managed_file_deleted_by_hand(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1",
                                     "public/public-assets/b.hbs": b"B1"})
        self.run_sync(img)
        self.s3.delete_object(Bucket=BUCKET, Key="public/public-assets/a.hbs")
        result = self.run_sync(img)
        self.assertFalse(result.up_to_date)
        self.assertEqual(result.uploaded, ["public/public-assets/a.hbs"])
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A1")
        self.assertEqual(self.state()["step_version"], "v10.0.1")
        self.assertNotIn("pending", self.state())

    def test_restart_gives_a_deleted_customized_file_the_default_back(self):
        self.put("public/public-assets/a.hbs", b"edited by hand")
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        self.run_sync(img)
        self.s3.delete_object(Bucket=BUCKET, Key="public/public-assets/a.hbs")
        self.run_sync(img)
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A1")
        self.assertEqual(self.state()["files"]["public/public-assets/a.hbs"]["status"], "managed")

    def test_restart_with_every_file_present_reads_no_object(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        self.run_sync(img)
        original = sync.object_hash
        self.addCleanup(setattr, sync, "object_hash", original)
        sync.object_hash = lambda *a: self.fail("the same-version path read an object")
        self.assertTrue(self.run_sync(img).up_to_date)

    def test_force_paths_replace_a_customized_file(self):
        self.put("public/public-assets/b.hbs", b"edited by hand")
        self.run_sync(self.image("v10.0.1", {"public/public-assets/b.hbs": b"B1"}),
                      force={"public/public-assets/b.hbs"})
        self.assertEqual(self.get("public/public-assets/b.hbs"), b"B1")
        self.assertEqual(self.state()["files"]["public/public-assets/b.hbs"]["status"], "managed")

    def race(self, other):
        """Run `other()` (another pod) right after this run reads the state."""
        original = sync.read_state
        calls = []

        def stale_read(s3, location):
            result = original(s3, location)
            if not calls:
                calls.append(1)
                sync.read_state = original
                other()
                sync.read_state = stale_read
            return result

        sync.read_state = stale_read
        self.addCleanup(setattr, sync, "read_state", original)

    def test_lost_race_rereads_state_and_succeeds_when_already_applied(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        self.race(lambda: self.run_sync(img))
        result = self.run_sync(img)
        self.assertTrue(result.up_to_date)
        self.assertEqual(self.state()["step_version"], "v10.0.1")
        self.assertNotIn("pending", self.state())

    def test_lost_race_to_another_version_fails_before_writing(self):
        newer = self.image("v10.0.2", {"public/public-assets/a.hbs": b"A2"})
        older = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        self.race(lambda: self.run_sync(newer))
        with self.assertRaises(sync.SyncError):
            self.run_sync(older)
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A2")
        self.assertEqual(self.state()["step_version"], "v10.0.2")

    def test_lost_race_to_a_lease_says_another_run_is_applying(self):
        self.run_sync(self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"}))

        def take_lease():
            state = self.state()
            state["pending"] = {"step_version": "v10.0.2", "run_id": "other",
                                "started_at": sync.now().isoformat(), "files": {}}
            self.put(STATE_KEY, json.dumps(state).encode())

        self.race(take_lease)
        with self.assertRaisesRegex(sync.SyncError, "another run is applying v10.0.2"):
            self.run_sync(self.image("v10.0.3", {"public/public-assets/a.hbs": b"A3"}))
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A1")

    def test_fresh_lease_of_another_run_blocks_without_writing(self):
        self.run_sync(self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"}))
        state = self.state()
        state["pending"] = {"step_version": "v10.0.2", "run_id": "other",
                            "started_at": sync.now().isoformat(), "files": {}}
        self.put(STATE_KEY, json.dumps(state).encode())
        with self.assertRaises(sync.SyncError):
            self.run_sync(self.image("v10.0.3", {"public/public-assets/a.hbs": b"A3"}))
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A1")

    def test_stale_lease_is_taken_over_and_its_writes_are_reconciled(self):
        v1 = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1",
                                    "public/public-assets/b.hbs": b"B1"})
        self.run_sync(v1)
        # A v10.0.2 run wrote a.hbs and a new file, then died before its state write.
        self.put("public/public-assets/a.hbs", b"A2")
        self.put("public/public-assets/new.hbs", b"N2")
        state = self.state()
        started = sync.now() - datetime.timedelta(seconds=sync.LEASE_SECONDS + 1)
        state["pending"] = {"step_version": "v10.0.2", "run_id": "dead",
                            "started_at": started.isoformat(),
                            "targets": state["targets"],
                            "files": {"public/public-assets/a.hbs": [sha(b"A2")],
                                      "public/public-assets/new.hbs": [sha(b"N2")]}}
        self.put(STATE_KEY, json.dumps(state).encode())
        result = self.run_sync(v1)
        self.assertFalse(result.up_to_date)
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A1")
        self.assertFalse(self.exists("public/public-assets/new.hbs"))
        self.assertNotIn("pending", self.state())
        self.assertEqual(self.state()["files"]["public/public-assets/a.hbs"]["status"], "managed")

    def interrupted_sync(self, image, public=PUBLIC):
        """A run that takes the lease and dies before it writes an object; the lease is then stale."""
        with mock.patch.object(sync, "upload", side_effect=sync.SyncError("died")):
            with self.assertRaises(sync.SyncError):
                self.run_sync(image, public=public)
        state = self.state()
        state["pending"]["started_at"] = "2020-01-01T00:00:00+00:00"
        self.put(STATE_KEY, json.dumps(state).encode())

    def test_lost_race_to_a_run_without_the_forced_path_is_not_a_success(self):
        path = "public/public-assets/a.hbs"
        self.run_sync(self.image("v10.0.1", {path: b"A1"}))
        self.put(path, b"edited")
        v2 = self.image("v10.0.2", {path: b"A2"})
        write = sync.write_state

        def other_run_first(*args):
            with mock.patch.object(sync, "write_state", write):
                self.run_sync(v2)
            return write(*args)

        with mock.patch.object(sync, "write_state", other_run_first):
            with self.assertRaisesRegex(sync.SyncError, "retry"):
                self.run_sync(v2, force=[path])
        self.assertEqual(self.get(path), b"edited")
        self.run_sync(v2, force=[path])
        self.assertEqual(self.get(path), b"A2")

    def test_run_that_stalls_after_taking_the_lease_stops_writing(self):
        a, b = "public/public-assets/a.hbs", "public/public-assets/b.hbs"
        self.run_sync(self.image("v10.0.1", {a: b"A1", b: b"B1"}))
        upload, real_now = sync.upload, sync.now

        def stall_after_upload(*args):
            upload(*args)
            clock.return_value = real_now() + datetime.timedelta(seconds=sync.LEASE_SECONDS)

        with mock.patch.object(sync, "now", return_value=real_now()) as clock, \
                mock.patch.object(sync, "upload", stall_after_upload):
            with self.assertRaisesRegex(sync.SyncError, "too slow"):
                self.run_sync(self.image("v10.0.2", {a: b"A2", b: b"B2"}))
        self.assertEqual(self.get(a), b"A2")
        self.assertEqual(self.get(b), b"B1")
        self.assertIn("pending", self.state())

    def test_lease_for_another_target_owns_nothing_in_this_one(self):
        path = "public/public-assets/new.hbs"
        v1 = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        self.run_sync(v1)
        self.put(path, b"N2")
        self.interrupted_sync(self.image("v10.0.2", {"public/public-assets/a.hbs": b"A1", path: b"N2"}),
                              public=f"{BUCKET}/other")
        result = self.run_sync(v1)
        self.assertEqual(self.get(path), b"N2")
        self.assertEqual(result.deleted, [])
        self.assertNotIn("pending", self.state())

    def test_interrupted_rollback_still_knows_the_interrupted_upgrade(self):
        path = "public/public-assets/a.hbs"
        v1 = self.image("v10.0.1", {path: b"A1"})
        self.run_sync(v1)
        self.interrupted_sync(self.image("v10.0.2", {path: b"A2"}))
        self.put(path, b"A2")
        self.interrupted_sync(v1)
        result = self.run_sync(v1)
        self.assertEqual(self.get(path), b"A1")
        self.assertEqual(result.customized, [])
        self.assertEqual(self.state()["files"][path], {"sha256": sha(b"A1"), "status": "managed"})

    def test_kept_file_the_version_no_longer_ships_is_not_offered_for_forcing(self):
        gone, kept = "public/public-assets/gone.hbs", "public/public-assets/a.hbs"
        self.run_sync(self.image("v10.0.1", {gone: b"G1", kept: b"A1"}))
        self.put(gone, b"edited")
        self.put(kept, b"edited")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            result = self.run_sync(self.image("v10.0.2", {kept: b"A2"}))
        self.assertEqual(self.get(gone), b"edited")
        self.assertEqual(sorted(result.customized), [kept, gone])
        self.assertIn(f"S3_DEFAULTS_FORCE_PATHS={kept}", out.getvalue())
        self.assertNotIn(f"S3_DEFAULTS_FORCE_PATHS={gone}", out.getvalue())
        self.assertIn(f"kept customized {gone} (v10.0.2 no longer has it", out.getvalue())

    def test_customized_file_equal_to_a_new_default_stays_customized(self):
        self.put("public/public-assets/b.hbs", b"C")
        self.run_sync(self.image("v10.0.1", {"public/public-assets/b.hbs": b"B1"}))
        self.run_sync(self.image("v10.0.2", {"public/public-assets/b.hbs": b"C"}))
        self.assertEqual(self.state()["files"]["public/public-assets/b.hbs"]["status"], "customized")
        self.run_sync(self.image("v10.0.3", {"public/public-assets/b.hbs": b"D"}))
        self.assertEqual(self.get("public/public-assets/b.hbs"), b"C")

    def test_new_public_target_is_synced_and_old_one_left_alone(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        self.run_sync(img)
        self.run_sync(img, public=f"{BUCKET}/public2")
        self.assertEqual(self.get("public2/public-assets/a.hbs"), b"A1")
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A1")
        self.run_sync(self.image("v10.0.2", {"public/public-assets/b.hbs": b"B2"}),
                      public=f"{BUCKET}/public2")
        self.assertEqual(self.get("public/public-assets/a.hbs"), b"A1")
        self.assertFalse(self.exists("public2/public-assets/a.hbs"))

    def test_state_without_targets_is_reconciled(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        self.run_sync(img)
        state = self.state()
        del state["targets"]
        self.put(STATE_KEY, json.dumps(state).encode())
        self.assertFalse(self.run_sync(img).up_to_date)
        self.assertIn("targets", self.state())

    def test_state_entry_for_an_unknown_target_is_ignored(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        self.run_sync(img)
        state = self.state()
        state["files"]["elsewhere/x.hbs"] = {"sha256": sha(b"X"), "status": "managed"}
        state["step_version"] = "v10.0.0"
        self.put(STATE_KEY, json.dumps(state).encode())
        self.run_sync(img)
        self.assertNotIn("elsewhere/x.hbs", self.state()["files"])

    def test_certs_json_is_not_replaced_if_created_after_the_check(self):
        img = self.image("v10.0.1", {"public/public-assets/a.hbs": b"A1"})
        original = self.s3.head_object

        def late_keycloak(**kw):
            if kw["Key"] == "public/certs.json":
                self.put("public/certs.json", b'{"keys": ["real"]}')
                raise sync.ClientError({"Error": {"Code": "404"}}, "HeadObject")
            return original(**kw)

        self.s3.head_object = late_keycloak
        self.run_sync(img)
        self.assertEqual(self.get("public/certs.json"), b'{"keys": ["real"]}')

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
