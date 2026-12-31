# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""Sync a Step version's default templates into an environment's object storage.

The image carries the templates of one Step tag and a manifest. The bucket keeps
`defaults/.state.json` in the private target: the version last applied and, per
file, the hash written and whether the file is still ours (`managed`) or was
edited by someone (`customized`). Customized files are never overwritten unless
listed in S3_DEFAULTS_FORCE_PATHS.

Before it changes any object, a run takes a lease: it writes `pending` (its
version, its targets and the hash of every file it is about to write) into the
state with a conditional write. Only the lease holder changes objects, so runs of different
versions never interleave. A lease older than LEASE_SECONDS belongs to a run that
died; the next run takes it over and treats the files it lists as written by the
sync, so a rollback after a failed upgrade puts them back. The hashes of several
dead runs add up until a run finishes.
"""

import datetime
import hashlib
import json
import mimetypes
import os
import sys
import uuid
from dataclasses import dataclass, field
from pathlib import Path

import boto3
import botocore.config
from botocore.exceptions import ClientError

STATE_KEY = "defaults/.state.json"
CERTS_KEY = "certs.json"
PUBLIC = "public"
PRIVATE = "election-event-documents"
MANAGED = "managed"
CUSTOMIZED = "customized"
NOT_FOUND = {"404", "NoSuchKey", "NotFound"}
CONDITIONAL_WRITES_UNSUPPORTED = {"NotImplemented"}
LOST_RACE = {"PreconditionFailed", "ConditionalRequestConflict"}
LEASE_SECONDS = 600
# A run stops writing at this age of its lease, well before another run may take it over.
WRITE_SECONDS = LEASE_SECONDS // 2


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
    obsolete: list = field(default_factory=list)  # the customized files this version no longer has


def parse_target(target: str) -> tuple[str, str]:
    """`bucket[/prefix]` -> (bucket, "prefix/" or "")."""
    target = target.strip().strip("/")
    if not target:
        raise SyncError("an S3 target must not be empty")
    bucket, _, prefix = target.partition("/")
    return bucket, f"{prefix}/" if prefix else ""


def now() -> datetime.datetime:
    return datetime.datetime.now(datetime.UTC)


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


def write_state(s3, location: tuple[str, str], state: dict, etag: str | None) -> str | None:
    """Write the state only if nobody changed it since we read it; return its new ETag."""
    bucket, key = location
    body = json.dumps(state, indent=2, sort_keys=True).encode()
    condition = {"IfMatch": etag} if etag else {"IfNoneMatch": "*"}
    try:
        return s3.put_object(Bucket=bucket, Key=key, Body=body, ContentType="application/json",
                             **condition).get("ETag")
    except ClientError as err:
        code = error_code(err)
        if code in LOST_RACE:
            raise LostRace() from err
        if code in CONDITIONAL_WRITES_UNSUPPORTED:
            print(f"warning: s3://{bucket} has no conditional writes; writing the state without a lock")
            try:
                return s3.put_object(Bucket=bucket, Key=key, Body=body,
                                     ContentType="application/json").get("ETag")
            except ClientError as retry_err:
                raise SyncError(f"writing s3://{bucket}/{key}: {retry_err}") from retry_err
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
    try:
        s3.put_object(Bucket=bucket, Key=key, Body=(image / "files" / manifest["certs"]).read_bytes(),
                      ContentType="application/json", IfNoneMatch="*")
    except ClientError as err:
        code = error_code(err)
        if code in LOST_RACE:
            return
        if code not in CONDITIONAL_WRITES_UNSUPPORTED:
            raise SyncError(f"writing s3://{bucket}/{key}: {err}") from err
        upload(s3, bucket, key, image / "files" / manifest["certs"])
    print(f"created s3://{bucket}/{key}")


def is_current(state: dict | None, manifest: dict, digest: str, targets: dict) -> bool:
    return bool(state) and "pending" not in state \
        and state.get("step_version") == manifest["step_version"] \
        and state.get("manifest_sha256") == digest and state.get("targets") == targets


def lease_is_stale(pending: dict) -> bool:
    try:
        started = datetime.datetime.fromisoformat(pending["started_at"])
    except (KeyError, TypeError, ValueError):
        return True
    return (now() - started).total_seconds() > LEASE_SECONDS


def is_ours(current: str, previous: dict | None, pending_shas: list) -> bool:
    """The object holds what the sync wrote: recorded as managed, or by a run that died."""
    if previous and previous.get("status") == MANAGED and previous.get("sha256") == current:
        return True
    return current in pending_shas


def decide(path: str, current: str | None, entry: dict, previous: dict | None,
           has_state: bool, force: set, pending_shas: list) -> str:
    """Return "upload", "keep" (already ours and identical) or "customized"."""
    if current is None:
        return "upload"
    if current == entry["sha256"]:
        if previous and previous.get("status") == CUSTOMIZED and path not in force:
            return "customized"
        return "keep"
    if path in force or is_ours(current, previous, pending_shas):
        return "upload"
    if (not has_state or previous is None) and current in entry.get("known_sha256", []):
        return "upload"
    return "customized"


def target_id(target: tuple[str, str]) -> str:
    bucket, prefix = target
    return f"{bucket}/{prefix}"


def owned_files(state: dict | None, targets: dict) -> dict:
    """The state's files, less those recorded for a target this run no longer writes to."""
    if not state:
        return {}
    recorded = state.get("targets")
    owned = {}
    for path, entry in state.get("files", {}).items():
        target = path.partition("/")[0]
        if target not in targets:
            continue
        if recorded is not None and recorded.get(target) != target_id(targets[target]):
            continue
        owned[path] = entry
    return owned


def leased_files(pending: dict | None, targets: dict) -> dict:
    """The hashes per file that dead runs may have written to this run's targets."""
    if not pending:
        return {}
    recorded = pending.get("targets", {})
    leased = {}
    for path, shas in pending.get("files", {}).items():
        target = path.partition("/")[0]
        if target in targets and recorded.get(target) == target_id(targets[target]):
            leased[path] = shas
    return leased


def missing_files(s3, state: dict, targets: dict) -> list:
    """The state's files that are no longer in the bucket, e.g. deleted by hand."""
    present = set()
    for name, (bucket, prefix) in targets.items():
        try:
            for page in s3.get_paginator("list_objects_v2").paginate(Bucket=bucket, Prefix=prefix):
                present.update(f"{name}/{obj['Key'][len(prefix):]}" for obj in page.get("Contents", []))
        except ClientError as err:
            raise SyncError(f"listing s3://{bucket}/{prefix}: {err}") from err
    return sorted(path for path in owned_files(state, targets) if path not in present)


def run(image: Path, config: Config, s3) -> Result:
    manifest_bytes = (image / "manifest.json").read_bytes()
    manifest = json.loads(manifest_bytes)
    digest = sha256(manifest_bytes)
    version = manifest["step_version"]
    targets = {PUBLIC: parse_target(config.public_target), PRIVATE: parse_target(config.private_target)}
    ids = {name: target_id(target) for name, target in targets.items()}
    private_bucket, private_prefix = targets[PRIVATE]
    state_location = (private_bucket, f"{private_prefix}{STATE_KEY}")

    state, etag = read_state(s3, state_location)
    ensure_certs(s3, image, manifest, targets[PUBLIC])
    result = Result()
    pending = (state or {}).get("pending")
    if pending and not lease_is_stale(pending):
        raise SyncError(f"a sync of {pending.get('step_version')} started at {pending.get('started_at')} "
                        f"is still running; retry later")
    if is_current(state, manifest, digest, ids) and not config.force_paths:
        missing = missing_files(s3, state, targets)
        if not missing:
            print(f"templates already at {version}")
            result.up_to_date = True
            return result
        print(f"{len(missing)} files of {version} are missing from the bucket: restoring them")
    if pending:
        print(f"taking over the lease of a sync of {pending.get('step_version')} "
              f"started at {pending.get('started_at')}")
    pending_files = leased_files(pending, targets)

    previous_files = owned_files(state, targets)
    files, uploads, deletes = {}, [], []
    for entry in manifest["files"]:
        bucket, prefix = targets[entry["target"]]
        key = f"{prefix}{entry['key']}"
        path = f"{entry['target']}/{entry['key']}"
        current = object_hash(s3, bucket, key)
        decision = decide(path, current, entry, previous_files.get(path), state is not None,
                          config.force_paths, pending_files.get(path, []))
        if decision == "upload":
            uploads.append((path, bucket, key, image / "files" / entry["target"] / entry["key"]))
            files[path] = {"sha256": entry["sha256"], "status": MANAGED}
        elif decision == "keep":
            files[path] = {"sha256": entry["sha256"], "status": MANAGED}
        else:
            result.customized.append(path)
            files[path] = {"sha256": current, "status": CUSTOMIZED}

    leftovers = {path: previous_files.get(path) for path in [*previous_files, *pending_files]}
    for path, previous in leftovers.items():
        if path in files:
            continue
        target, _, rest = path.partition("/")
        bucket, prefix = targets[target]
        key = f"{prefix}{rest}"
        current = object_hash(s3, bucket, key)
        if current is None:
            continue
        if is_ours(current, previous, pending_files.get(path, [])):
            deletes.append((path, bucket, key))
        else:
            result.customized.append(path)
            result.obsolete.append(path)
            files[path] = {"sha256": current, "status": CUSTOMIZED}

    if uploads or deletes:
        started = now()
        leased = dict(pending_files)
        for path, *_ in uploads:
            leased[path] = sorted({*leased.get(path, []), files[path]["sha256"]})
        lease = dict(state or {}, pending={
            "step_version": version,
            "run_id": uuid.uuid4().hex,
            "started_at": started.isoformat(timespec="seconds"),
            "targets": ids,
            "files": leased,
        })
        try:
            etag = write_state(s3, state_location, lease, etag)
        except LostRace:
            return lost_race(s3, state_location, manifest, digest, ids, config.force_paths, result)
        for path, bucket, key, source in uploads:
            check_lease_time(started)
            upload(s3, bucket, key, source)
            result.uploaded.append(path)
        for path, bucket, key in deletes:
            check_lease_time(started)
            try:
                s3.delete_object(Bucket=bucket, Key=key)
            except ClientError as err:
                raise SyncError(f"deleting s3://{bucket}/{key}: {err}") from err
            result.deleted.append(path)

    new_state = {
        "step_version": version,
        "manifest_sha256": digest,
        "applied_at": now().isoformat(timespec="seconds"),
        "targets": ids,
        "files": files,
    }
    try:
        write_state(s3, state_location, new_state, etag)
    except LostRace:
        if uploads or deletes:
            raise SyncError(f"another run took over the lease while applying {version}; retry") from None
        return lost_race(s3, state_location, manifest, digest, ids, config.force_paths, result)

    for path in result.uploaded:
        print(f"uploaded {path}")
    for path in result.deleted:
        print(f"deleted {path}")
    for path in sorted(set(result.customized)):
        if path in result.obsolete:
            print(f"kept customized {path} ({version} no longer has it: delete it from the bucket if unused)")
        else:
            print(f"kept customized {path} (set S3_DEFAULTS_FORCE_PATHS={path} to replace it)")
    print(f"templates at {version}: {len(result.uploaded)} uploaded, {len(result.deleted)} deleted, "
          f"{len(set(result.customized))} customized")
    return result


def check_lease_time(started: datetime.datetime) -> None:
    if (now() - started).total_seconds() > WRITE_SECONDS:
        raise SyncError("too slow: stopped writing before the lease runs out; retry later")


def lost_race(s3, state_location: tuple[str, str], manifest: dict, digest: str, ids: dict,
              force: set, result: Result) -> Result:
    winner, _ = read_state(s3, state_location)
    if is_current(winner, manifest, digest, ids):
        if any(winner["files"].get(path, {}).get("status") == CUSTOMIZED for path in force):
            raise SyncError(f"another run applied {manifest['step_version']} without replacing the files in "
                            f"S3_DEFAULTS_FORCE_PATHS; retry")
        print(f"another pod applied {manifest['step_version']} first")
        result.up_to_date = True
        return result
    pending = (winner or {}).get("pending")
    if pending:
        raise SyncError(f"another run is applying {pending.get('step_version')} (started at "
                        f"{pending.get('started_at')}) while this one applies {manifest['step_version']}; "
                        f"retry later")
    raise SyncError(f"another run applied {(winner or {}).get('step_version')} while this one applies "
                    f"{manifest['step_version']}; retry")


def main() -> int:
    image = Path(os.environ.get("S3_DEFAULTS_IMAGE_DIR", "/s3-defaults"))
    try:
        config = Config.from_env()
        # One call, retries included, must end well within LEASE_SECONDS - WRITE_SECONDS.
        client_config = botocore.config.Config(connect_timeout=10, read_timeout=30,
                                               retries={"mode": "standard", "total_max_attempts": 4})
        s3 = boto3.client("s3", endpoint_url=config.endpoint_url, config=client_config)
        run(image, config, s3)
    except SyncError as err:
        print(f"error: {err}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
