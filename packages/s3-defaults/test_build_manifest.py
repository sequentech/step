# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

import hashlib
import json
import subprocess
import tempfile
import unittest
from pathlib import Path

import build_manifest

ASSETS = ".devcontainer/minio/public-assets"
REALMS = ".devcontainer/keycloak/import"
TENANT = "tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5.json"


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class BuildManifestTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = Path(self.tmp.name) / "repo"
        self.repo.mkdir()
        self.git("init", "-q")
        self.git("config", "user.email", "t@example.com")
        self.git("config", "user.name", "t")
        self.commit({f"{ASSETS}/a.hbs": b"A0", f"{ASSETS}/a.hbs.license": b"x",
                     f"{REALMS}/{TENANT}": b"T0", f"{REALMS}/{TENANT}.license": b"x",
                     ".devcontainer/minio/certs.json": b'{"keys": []}'}, tag="v9.0.0")
        self.commit({f"{ASSETS}/a.hbs": b"A1", f"{REALMS}/{TENANT}": b"T1"}, tag="v10.0.0")
        self.commit({f"{ASSETS}/a.hbs": b"A2", f"{ASSETS}/new.json": b"N2"}, tag="v10.0.1")

    def git(self, *args) -> str:
        return subprocess.run(["git", "-C", str(self.repo), *args], check=True,
                              capture_output=True, text=True).stdout

    def commit(self, files: dict, tag: str):
        for path, data in files.items():
            p = self.repo / path
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(data)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", tag)
        self.git("tag", tag)

    def build(self, ref: str, version: str) -> tuple[dict, Path]:
        out = Path(self.tmp.name) / f"out-{version}"
        build_manifest.build(self.repo, ref, version, out)
        return json.loads((out / "manifest.json").read_text()), out

    def entries(self, manifest):
        return {f"{e['target']}/{e['key']}": e for e in manifest["files"]}

    def test_v10_includes_assets_and_realm_defaults_with_targets(self):
        manifest, out = self.build("v10.0.1", "v10.0.1")
        entries = self.entries(manifest)
        self.assertEqual(manifest["step_version"], "v10.0.1")
        self.assertEqual(set(entries), {
            "public/public-assets/a.hbs",
            "public/public-assets/new.json",
            f"election-event-documents/defaults/keycloak/{TENANT}",
        })
        self.assertEqual(entries["public/public-assets/a.hbs"]["sha256"], sha(b"A2"))
        self.assertEqual((out / "files/public/public-assets/a.hbs").read_bytes(), b"A2")
        self.assertEqual((out / f"files/election-event-documents/defaults/keycloak/{TENANT}").read_bytes(), b"T1")

    def test_known_hashes_cover_every_earlier_release(self):
        manifest, _ = self.build("v10.0.1", "v10.0.1")
        entries = self.entries(manifest)
        self.assertEqual(set(entries["public/public-assets/a.hbs"]["known_sha256"]),
                         {sha(b"A0"), sha(b"A1"), sha(b"A2")})
        self.assertEqual(set(entries[f"election-event-documents/defaults/keycloak/{TENANT}"]["known_sha256"]),
                         {sha(b"T0"), sha(b"T1")})

    def test_v9_only_has_public_assets(self):
        manifest, _ = self.build("v9.0.0", "v9.0.0")
        self.assertEqual(set(self.entries(manifest)), {"public/public-assets/a.hbs"})

    def test_license_files_are_left_out(self):
        manifest, _ = self.build("v10.0.1", "v10.0.1")
        self.assertFalse(any(k.endswith(".license") for k in self.entries(manifest)))

    def test_certs_placeholder_is_shipped(self):
        manifest, out = self.build("v10.0.1", "v10.0.1")
        self.assertEqual(manifest["certs"], "certs.json")
        self.assertEqual((out / "files/certs.json").read_bytes(), b'{"keys": []}')

    def test_rejects_a_version_that_is_not_a_release(self):
        with self.assertRaises(ValueError):
            build_manifest.major_version("main")

    def test_non_release_builds_include_realm_defaults(self):
        manifest, _ = self.build("v10.0.1", "pr-1234")
        self.assertIn(f"election-event-documents/defaults/keycloak/{TENANT}", self.entries(manifest))


if __name__ == "__main__":
    unittest.main()
