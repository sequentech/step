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
manifest hash, and per file the hash written and its status.

| File in the bucket | What happens |
|---|---|
| missing | uploaded, `managed` |
| same hash as this version | nothing, `managed` |
| same hash as the state (written by the sync, unchanged) | replaced, `managed` |
| not in the state yet, hash of an earlier release of the file | replaced, `managed` |
| anything else | kept, `customized`, listed in the log |

A file removed from a release is deleted when it is still `managed` and unchanged.
The state is written last with a conditional write (`If-Match`, or `If-None-Match`
for the first one); a pod that loses the race reads the state again and succeeds if
it already holds this version. With the same version and manifest already applied,
the sync only checks `certs.json` and exits. Going back to an older image follows the
same rules. `certs.json` is never tracked: Keycloak publishes the real keys there.

## Configuration

| Variable | Example (AWS) | Example (MinIO) |
|---|---|---|
| `S3_DEFAULTS_PUBLIC_TARGET` | `sequent-<env>-bucket-<region>-<account>/public` | `public` |
| `S3_DEFAULTS_PRIVATE_TARGET` | `sequent-<env>-bucket-<region>-<account>/election-event-documents` | `election-event-documents` |
| `S3_DEFAULTS_ENDPOINT_URL` | unset | `http://minio:9000` |
| `S3_DEFAULTS_FORCE_PATHS` | `public/public-assets/electoral_results_system.hbs` | |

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
