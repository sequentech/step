# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""Sync a Step version's default templates into an environment's object storage.

The image carries the templates of one Step tag and a manifest. The bucket keeps
`defaults/.state.json` in the private target: the version last applied and, per
file, the hash written and whether the file is still ours (`managed`) or was
edited by someone (`customized`). Customized files are never overwritten unless
listed in S3_DEFAULTS_FORCE_PATHS.
"""

import datetime
import hashlib
import json
import mimetypes
import os
import sys
from dataclasses import dataclass, field
from pathlib import Path

import boto3
from botocore.exceptions import ClientError

STATE_KEY = "defaults/.state.json"
CERTS_KEY = "certs.json"
PUBLIC = "public"
PRIVATE = "election-event-documents"
MANAGED = "managed"
CUSTOMIZED = "customized"
NOT_FOUND = {"404", "NoSuchKey", "NotFound"}
CONDITIONAL_WRITES_UNSUPPORTED = {"NotImplemented"}


class SyncError(Exception):
    pass


class LostRace(Exception):
    pass


@dataclass
class Config:
    public_target: str
    private_target: str
    endpoint_url: str | None
    force_paths: set = field(default_factory=set)

    @classmethod
    def from_env(cls) -> "Config":
        try:
            public = os.environ["S3_DEFAULTS_PUBLIC_TARGET"]
            private = os.environ["S3_DEFAULTS_PRIVATE_TARGET"]
        except KeyError as err:
            raise SyncError(f"{err.args[0]} must be set") from err
        force = {p.strip() for p in os.environ.get("S3_DEFAULTS_FORCE_PATHS", "").split(",") if p.strip()}
        return cls(public, private, os.environ.get("S3_DEFAULTS_ENDPOINT_URL") or None, force)


@dataclass
class Result:
    up_to_date: bool = False
    uploaded: list = field(default_factory=list)
    deleted: list = field(default_factory=list)
    customized: list = field(default_factory=list)


def parse_target(target: str) -> tuple[str, str]:
    """`bucket[/prefix]` -> (bucket, "prefix/" or "")."""
    target = target.strip().strip("/")
    if not target:
        raise SyncError("an S3 target must not be empty")
    bucket, _, prefix = target.partition("/")
    return bucket, f"{prefix}/" if prefix else ""


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def error_code(err: ClientError) -> str:
    return err.response.get("Error", {}).get("Code", "")


def object_hash(s3, bucket: str, key: str) -> str | None:
    try:
        return sha256(s3.get_object(Bucket=bucket, Key=key)["Body"].read())
    except ClientError as err:
        if error_code(err) in NOT_FOUND:
            return None
        raise SyncError(f"reading s3://{bucket}/{key}: {err}") from err


def read_state(s3, location: tuple[str, str]) -> tuple[dict | None, str | None]:
    bucket, key = location
    try:
        obj = s3.get_object(Bucket=bucket, Key=key)
    except ClientError as err:
        if error_code(err) in NOT_FOUND:
            return None, None
        raise SyncError(f"reading s3://{bucket}/{key}: {err}") from err
    try:
        return json.loads(obj["Body"].read()), obj["ETag"]
    except ValueError as err:
        raise SyncError(f"s3://{bucket}/{key} is not valid JSON") from err


def write_state(s3, location: tuple[str, str], state: dict, etag: str | None) -> None:
    """Write the state only if nobody changed it since we read it."""
    bucket, key = location
    body = json.dumps(state, indent=2, sort_keys=True).encode()
    condition = {"IfMatch": etag} if etag else {"IfNoneMatch": "*"}
    try:
        s3.put_object(Bucket=bucket, Key=key, Body=body, ContentType="application/json", **condition)
    except ClientError as err:
        code = error_code(err)
        if code == "PreconditionFailed" or code == "ConditionalRequestConflict":
            raise LostRace() from err
        if code in CONDITIONAL_WRITES_UNSUPPORTED:
            print(f"warning: s3://{bucket} has no conditional writes; writing the state without a lock")
            s3.put_object(Bucket=bucket, Key=key, Body=body, ContentType="application/json")
            return
        raise SyncError(f"writing s3://{bucket}/{key}: {err}") from err


def upload(s3, bucket: str, key: str, source: Path) -> None:
    content_type = mimetypes.guess_type(source.name)[0] or "application/octet-stream"
    try:
        s3.put_object(Bucket=bucket, Key=key, Body=source.read_bytes(), ContentType=content_type)
    except ClientError as err:
        raise SyncError(f"writing s3://{bucket}/{key}: {err}") from err


def ensure_certs(s3, image: Path, manifest: dict, target: tuple[str, str]) -> None:
    """An empty JWKS placeholder until Keycloak publishes its keys. Never replaced."""
    if not manifest.get("certs"):
        return
    bucket, prefix = target
    key = f"{prefix}{CERTS_KEY}"
    try:
        s3.head_object(Bucket=bucket, Key=key)
        return
    except ClientError as err:
        if error_code(err) not in NOT_FOUND:
            raise SyncError(f"reading s3://{bucket}/{key}: {err}") from err
    upload(s3, bucket, key, image / "files" / manifest["certs"])
    print(f"created s3://{bucket}/{key}")


def is_current(state: dict | None, manifest: dict, digest: str) -> bool:
    return bool(state) and state.get("step_version") == manifest["step_version"] \
        and state.get("manifest_sha256") == digest


def decide(path: str, current: str | None, entry: dict, previous: dict | None,
           has_state: bool, force: set) -> str:
    """Return "upload", "keep" (already ours and identical) or "customized"."""
    if current is None:
        return "upload"
    if current == entry["sha256"]:
        return "keep"
    if path in force:
        return "upload"
    if previous and previous.get("status") == MANAGED and previous.get("sha256") == current:
        return "upload"
    if (not has_state or previous is None) and current in entry.get("known_sha256", []):
        return "upload"
    return "customized"


def run(image: Path, config: Config, s3) -> Result:
    manifest_bytes = (image / "manifest.json").read_bytes()
    manifest = json.loads(manifest_bytes)
    digest = sha256(manifest_bytes)
    version = manifest["step_version"]
    targets = {PUBLIC: parse_target(config.public_target), PRIVATE: parse_target(config.private_target)}
    private_bucket, private_prefix = targets[PRIVATE]
    state_location = (private_bucket, f"{private_prefix}{STATE_KEY}")

    state, etag = read_state(s3, state_location)
    ensure_certs(s3, image, manifest, targets[PUBLIC])
    result = Result()
    if is_current(state, manifest, digest) and not config.force_paths:
        print(f"templates already at {version}")
        result.up_to_date = True
        return result

    previous_files = (state or {}).get("files", {})
    files = {}
    for entry in manifest["files"]:
        bucket, prefix = targets[entry["target"]]
        key = f"{prefix}{entry['key']}"
        path = f"{entry['target']}/{entry['key']}"
        current = object_hash(s3, bucket, key)
        decision = decide(path, current, entry, previous_files.get(path), state is not None, config.force_paths)
        if decision == "upload":
            upload(s3, bucket, key, image / "files" / entry["target"] / entry["key"])
            result.uploaded.append(path)
            files[path] = {"sha256": entry["sha256"], "status": MANAGED}
        elif decision == "keep":
            files[path] = {"sha256": entry["sha256"], "status": MANAGED}
        else:
            result.customized.append(path)
            files[path] = {"sha256": current, "status": CUSTOMIZED}

    for path, previous in previous_files.items():
        if path in files:
            continue
        target, _, rest = path.partition("/")
        if target not in targets:
            continue
        bucket, prefix = targets[target]
        key = f"{prefix}{rest}"
        current = object_hash(s3, bucket, key)
        if current is None:
            continue
        if previous.get("status") == MANAGED and previous.get("sha256") == current:
            try:
                s3.delete_object(Bucket=bucket, Key=key)
            except ClientError as err:
                raise SyncError(f"deleting s3://{bucket}/{key}: {err}") from err
            result.deleted.append(path)
        else:
            result.customized.append(path)
            files[path] = {"sha256": current, "status": CUSTOMIZED}

    new_state = {
        "step_version": version,
        "manifest_sha256": digest,
        "applied_at": datetime.datetime.now(datetime.UTC).isoformat(timespec="seconds"),
        "files": files,
    }
    try:
        write_state(s3, state_location, new_state, etag)
    except LostRace:
        winner, _ = read_state(s3, state_location)
        if is_current(winner, manifest, digest):
            print(f"another pod applied {version} first")
            result.up_to_date = True
            return result
        raise SyncError(
            f"the state changed to {(winner or {}).get('step_version')} while applying {version}; retry"
        ) from None

    for path in result.uploaded:
        print(f"uploaded {path}")
    for path in result.deleted:
        print(f"deleted {path}")
    for path in sorted(set(result.customized)):
        print(f"kept customized {path} (set S3_DEFAULTS_FORCE_PATHS={path} to replace it)")
    print(f"templates at {version}: {len(result.uploaded)} uploaded, {len(result.deleted)} deleted, "
          f"{len(set(result.customized))} customized")
    return result


def main() -> int:
    image = Path(os.environ.get("S3_DEFAULTS_IMAGE_DIR", "/s3-defaults"))
    try:
        config = Config.from_env()
        s3 = boto3.client("s3", endpoint_url=config.endpoint_url)
        run(image, config, s3)
    except SyncError as err:
        print(f"error: {err}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
