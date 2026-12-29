# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""Collect a Step ref's default templates and write the manifest sync.py reads.

Usage: build_manifest.py --repo <step checkout with tags> --ref <tag> --version <vX.Y.Z> --out <dir>

Each file records its hash at --ref and its hashes in every release tag, so the
first sync on an environment can tell an old default from a file someone edited.
"""

import argparse
import hashlib
import json
import re
import subprocess
from pathlib import Path

PUBLIC = "public"
PRIVATE = "election-event-documents"
ASSETS_DIR = ".devcontainer/minio/public-assets"
REALMS_DIR = ".devcontainer/keycloak/import"
REALM_PATTERN = re.compile(r"^tenant-[^/]*\.json$")
CERTS_SOURCE = ".devcontainer/minio/certs.json"
RELEASE_TAG = re.compile(r"^v(\d+)\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$")
# Windmill reads the Keycloak realm defaults from S3 since v10.0.0.
REALM_DEFAULTS_SINCE_MAJOR = 10


def major_version(version: str) -> int:
    match = RELEASE_TAG.match(version)
    if not match:
        raise ValueError(f"{version!r} is not a release version (vX.Y.Z[-suffix])")
    return int(match.group(1))


def includes_realm_defaults(version: str) -> bool:
    """Release builds follow their major; other builds (PRs, branches) are current code."""
    try:
        return major_version(version) >= REALM_DEFAULTS_SINCE_MAJOR
    except ValueError:
        return True


def git(repo: Path, *args: str, data: bytes | None = None) -> bytes:
    return subprocess.run(["git", "-C", str(repo), *args], input=data, check=True,
                          capture_output=True).stdout


def tree(repo: Path, ref: str, directory: str) -> dict[str, str]:
    """{path: blob id} of the files under directory at ref."""
    out = git(repo, "ls-tree", "-r", "-z", ref, "--", directory).decode()
    blobs = {}
    for item in filter(None, out.split("\0")):
        meta, path = item.split("\t", 1)
        if meta.split()[1] == "blob" and not path.endswith(".license"):
            blobs[path] = meta.split()[2]
    return blobs


def target_of(path: str) -> tuple[str, str] | None:
    if path.startswith(f"{ASSETS_DIR}/"):
        return PUBLIC, "public-assets/" + path[len(ASSETS_DIR) + 1:]
    if path.startswith(f"{REALMS_DIR}/") and REALM_PATTERN.match(path[len(REALMS_DIR) + 1:]):
        return PRIVATE, "defaults/keycloak/" + path[len(REALMS_DIR) + 1:]
    return None


def blob_hashes(repo: Path, blob_ids: set[str]) -> dict[str, str]:
    hashes = {}
    for blob in blob_ids:
        hashes[blob] = hashlib.sha256(git(repo, "cat-file", "blob", blob)).hexdigest()
    return hashes


def build(repo: Path, ref: str, version: str, out: Path) -> dict:
    include_realms = includes_realm_defaults(version)
    current = {**tree(repo, ref, ASSETS_DIR), **(tree(repo, ref, REALMS_DIR) if include_realms else {})}
    current = {p: b for p, b in current.items() if target_of(p)}

    history: dict[str, set[str]] = {p: {b} for p, b in current.items()}
    for tag in git(repo, "tag", "--list", "v*").decode().split():
        if not RELEASE_TAG.match(tag):
            continue
        for path, blob in {**tree(repo, tag, ASSETS_DIR), **tree(repo, tag, REALMS_DIR)}.items():
            if path in history:
                history[path].add(blob)
    hashes = blob_hashes(repo, set().union(*history.values()) if history else set())

    files = []
    for path in sorted(current):
        target, key = target_of(path)
        dest = out / "files" / target / key
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(git(repo, "cat-file", "blob", current[path]))
        files.append({
            "target": target,
            "key": key,
            "sha256": hashes[current[path]],
            "known_sha256": sorted({hashes[b] for b in history[path]}),
        })

    manifest = {"step_version": version, "files": files}
    certs_blob = tree(repo, ref, CERTS_SOURCE).get(CERTS_SOURCE)
    if certs_blob:
        (out / "files").mkdir(parents=True, exist_ok=True)
        (out / "files" / "certs.json").write_bytes(git(repo, "cat-file", "blob", certs_blob))
        manifest["certs"] = "certs.json"
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
    return manifest


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path("."))
    parser.add_argument("--ref", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    manifest = build(args.repo, args.ref, args.version, args.out)
    print(f"{args.version}: {len(manifest['files'])} files")


if __name__ == "__main__":
    main()
