<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# s3-defaults

One image per Step tag with that tag's default templates, and a sync that puts
them in an environment's object storage before the services start.

| Source in this repo | Bucket path |
|---|---|
| `.devcontainer/minio/public-assets/**` | `<public>/public-assets/**` |
| `.devcontainer/keycloak/import/tenant-*.json` (v10 and later) | `<private>/defaults/keycloak/*` |
| `.devcontainer/minio/certs.json` | `<public>/certs.json`, only if missing |

## State

The sync keeps `<private>/defaults/.state.json`: the Step version applied, the
manifest hash, the two targets, and per file the hash written and its status.

| File in the bucket | What happens |
|---|---|
| missing | uploaded, `managed` |
| same hash as this version | nothing; stays `customized` if it was, else `managed` |
| same hash as the state, status `managed` (written by the sync, unchanged) | replaced, `managed` |
| same hash as a stale lease's file (written by a run that died) | replaced, `managed` |
| not in the state yet, hash of an earlier release of the file | replaced, `managed` |
| anything else | kept, `customized`, listed in the log |

A file removed from a release is deleted when it is still `managed` and unchanged.
Files recorded for a target the sync no longer writes to (a changed
`S3_DEFAULTS_PUBLIC_TARGET`) are left where they are.

Before it changes any object, a run takes a lease: it writes `pending` into the
state (its version, a run id, the start time, its targets and the hash of each file
it will write) with a conditional write (`If-Match`, or `If-None-Match` for the first one).
Only the lease holder changes objects, and it writes the final state, without
`pending`, last. A run that loses the race reads the state again and succeeds if it
already holds this version, else exits non-zero, naming the run that holds the lease. A run that finds a lease younger
than 10 minutes exits non-zero, so its init container is retried. A run stops
writing when its own lease is 5 minutes old, so a stalled run can't overwrite its
successor's files. A lease older than 10 minutes is from a run that died: the next run takes it over, and its listed files count as
written by the sync in the targets that run wrote to, so going back to an older image
after a failed upgrade restores them. If that run dies too, the hashes of both are kept
until a run finishes. All of this needs conditional writes: on a backend without them the sync
warns and writes the state unconditionally, and runs must not overlap.

With the same version, manifest and targets already applied and no lease, the sync
checks `certs.json`, lists the two targets once and exits. If a file of the state is
no longer there (deleted by hand), it runs as above and uploads it again, `managed`. Going back to an older image follows the same
rules. `certs.json` is created with `If-None-Match` and never tracked: Keycloak
publishes the real keys there.

## Configuration

| Variable | Example (AWS) | Example (MinIO) |
|---|---|---|
| `S3_DEFAULTS_PUBLIC_TARGET` | `sequent-<env>-bucket-<region>-<account>/public` | `public` |
| `S3_DEFAULTS_PRIVATE_TARGET` | `sequent-<env>-bucket-<region>-<account>/election-event-documents` | `election-event-documents` |
| `S3_DEFAULTS_ENDPOINT_URL` | unset | `http://minio:9000` |
| `S3_DEFAULTS_FORCE_PATHS` | `public/public-assets/electoral_results_system.hbs` | |

`S3_DEFAULTS_FORCE_PATHS` (comma-separated) replaces those files even when
customized, and skips the same-version exit. While it is set, every restart replaces
them again if they were edited since: remove it after the one-time replacement.

A target is `bucket[/prefix]`; it must match what windmill reads through
`AWS_S3_PUBLIC_BUCKET`, `AWS_S3_BUCKET` and its S3 URIs. Credentials and region come
from the standard AWS chain (IRSA, web identity token, or `AWS_ACCESS_KEY_ID`).
Any access error exits non-zero, so the pod does not start without its templates.

## Build and test

```bash
python3 build_manifest.py --repo ../.. --ref v10.0.1 --version v10.0.1 --out build
docker build -t s3-defaults:v10.0.1 .
pip install -r requirements-test.txt && python3 -m unittest
```

`build_manifest.py` needs the repository's tags: the hashes of earlier releases let
the first sync on an existing environment tell an old default from an edited file.
