---
id: developers_windmill
title: Developers Windmill
---

<!--
SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

## Ballot receipt tracker links

Windmill builds receipt tracker links from `VOTING_PORTAL_URL` and the ballot's
authorized tenant, election event, election and ballot ID. Configure an absolute
HTTP(S) base URL without credentials, query parameters or a fragment; a path
prefix and trailing slash are supported. Both portal settings ignore surrounding
whitespace and report their setting name when validation fails.
When `KIOSK_VOTING_PORTAL_URL` is set,
a receipt requested from that origin uses the configured kiosk base instead.
Selecting a distinct configured kiosk origin also restores the fixed `?kiosk`
login flag for older portal requests that omitted their query string.

The existing `ballot_tracker_url` request and task fields remain compatible,
including for queued tasks, but only select a configured kiosk origin and the
fixed `?kiosk` login flag on a configured portal origin. Other client paths and
query parameters are ignored. Receipt templates still receive the
`ballot_tracker_url` variable as a complete link. Existing deployed and custom
templates need no migration, and all PDF renderer backends receive the same
server-built link. Restart Windmill workers after updating the code or these
URL settings.

## Password-policy cache

Harvest and Windmill share the sequent-core password-policy reader. Each process
caches successful reads per realm. Set `KEYCLOAK_PASSWORD_POLICY_CACHE_TTL_SECS`
in those services to control the lifetime in seconds; unset or invalid values
use 30 seconds, and `0` disables reuse. Restart the processes after changing it.

Saving a policy invalidates that realm in the process handling the update.
Other replicas observe the change after their entries expire. Cold reads and
password writes still require Keycloak.

To verify with debug logging, open an event's Password Policy settings, then
change a test voter's password within the TTL. The first policy read logs
`Fetching realm password policy from Keycloak`; subsequent reads on the same
process log `Using cached realm password policy`. Saving a changed policy logs
`Invalidated realm password policy cache`; the next read fetches it again.
After the TTL expires, another read also fetches it again. Voter information
letter validation and generation use this reader too. Listing voters reads
user-profile configuration separately and does not exercise this cache.

## Default Keycloak realm templates

Windmill loads the default tenant and election-event Keycloak realm templates
from the private S3-compatible object store. The object keys are configured with
the following environment variables and are relative to `AWS_S3_BUCKET`:

| Variable | Development value |
| --- | --- |
| `KEYCLOAK_TENANT_REALM_CONFIG_S3_KEY` | `defaults/keycloak/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5.json` |
| `KEYCLOAK_ELECTION_EVENT_REALM_CONFIG_S3_KEY` | `defaults/keycloak/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-33f18502-a67c-4853-8333-a58630663559.json` |

Keys must not start with `/`. The files in `.devcontainer/keycloak/import/`
are the source of truth. In development, remote-compose, and air-gapped
deployments, `configure-minio` uploads both templates to the private bucket
before Windmill starts. It overwrites same-key objects each time it runs, so the
`logs.reset.minio` VS Code task re-provisions templates after local edits.
Keycloak mounts the source directory directly for its startup realm import.

### Production provisioning

Upload both realm templates before deploying a Windmill version that uses the
S3 key variables. In AWS, `AWS_S3_BUCKET` is normally the private logical prefix
inside the physical client bucket.

```bash
export PRIVATE_BUCKET="<physical-client-bucket>"
export PRIVATE_PREFIX="election-event-documents"
export KEYCLOAK_TENANT_REALM_CONFIG_S3_KEY="defaults/keycloak/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5.json"
export KEYCLOAK_ELECTION_EVENT_REALM_CONFIG_S3_KEY="defaults/keycloak/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-33f18502-a67c-4853-8333-a58630663559.json"

PRIVATE_ROOT="s3://${PRIVATE_BUCKET}"
if [ -n "$PRIVATE_PREFIX" ]; then
  PRIVATE_ROOT="${PRIVATE_ROOT}/${PRIVATE_PREFIX}"
fi
aws s3 cp \
  .devcontainer/keycloak/import/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5.json \
  "${PRIVATE_ROOT}/${KEYCLOAK_TENANT_REALM_CONFIG_S3_KEY}"
aws s3 cp \
  .devcontainer/keycloak/import/tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-33f18502-a67c-4853-8333-a58630663559.json \
  "${PRIVATE_ROOT}/${KEYCLOAK_ELECTION_EVENT_REALM_CONFIG_S3_KEY}"
```

Verify each upload against the physical bucket. The object key is the logical
prefix, when present, followed by the configured realm key.

```bash
TENANT_OBJECT_KEY="${KEYCLOAK_TENANT_REALM_CONFIG_S3_KEY}"
EVENT_OBJECT_KEY="${KEYCLOAK_ELECTION_EVENT_REALM_CONFIG_S3_KEY}"
if [ -n "$PRIVATE_PREFIX" ]; then
  TENANT_OBJECT_KEY="${PRIVATE_PREFIX}/${TENANT_OBJECT_KEY}"
  EVENT_OBJECT_KEY="${PRIVATE_PREFIX}/${EVENT_OBJECT_KEY}"
fi

aws s3api head-object --bucket "$PRIVATE_BUCKET" --key "$TENANT_OBJECT_KEY"
aws s3api head-object --bucket "$PRIVATE_BUCKET" --key "$EVENT_OBJECT_KEY"
```

For an existing deployment, replace
`KEYCLOAK_TENANT_REALM_CONFIG_PATH` and
`KEYCLOAK_ELECTION_EVENT_REALM_CONFIG_PATH` with the corresponding `*_S3_KEY`
variables. Upload the objects first, then deploy the Step, beyond, and gitops
configuration changes together. The Windmill error for a missing object names
the configured bucket and key.

### Tenant realm clients

When Windmill creates a tenant realm from the template, it sets these clients:

| Client | Settings |
| --- | --- |
| `admin-portal` | Root URL and home URL `ADMIN_PORTAL_URL`. Valid redirect URIs `<ADMIN_PORTAL_URL>/*`. Web origins and valid post logout redirect URIs `+`. PKCE method `S256`. No valid request URIs. |
| `account-console` | Root URL `${authBaseUrl}`. Valid redirect URIs `/realms/<realm>/account/*`, the realm's own account console. Web origins and valid post logout redirect URIs `+`. PKCE method `S256`. No valid request URIs. |
| `cli-account-admin` | No valid redirect URIs and no web origins. This client is for direct access grants only. |

Set `ADMIN_PORTAL_URL` in Windmill to the admin portal URL, for example
`https://admin.example.com`. Creating a tenant or importing a tenant
configuration fails while it is unset.

The same settings are in the tenant realm template in
`.devcontainer/keycloak/import/`, which MinIO uploads to
`KEYCLOAK_TENANT_REALM_CONFIG_S3_KEY` for Windmill to read. It lists
`http://127.0.0.1:3002` and `http://localhost:3002` for development, and
`.devcontainer/remote-deployment/configure-environment.sh` replaces them with
the remote deployment admin portal URL. Deployments that keep their own copy of
the tenant realm template should apply the same settings to it.

Windmill does not change the clients of a realm that already exists. For each
existing `tenant-<id>` realm, apply the settings above to its `admin-portal`,
`account-console` and `cli-account-admin` clients in the Keycloak admin
console, and list every URL that serves the admin portal.

## Login hint prefill configuration

Voting Portal notification links can carry bounded `login_hint__<field>` query
parameters on tenant/event `/login` and `/enroll` routes. The portal validates
the complete hint set, removes it from browser history, and appends accepted
values to the URL generated by `keycloak-js`. A `username` hint is also sent as
the standard OIDC `login_hint`.

Keycloak stores the additional authorization-request parameters as client notes.
The voter-enrollment provider accepts at most five hints, with field names
matching `[A-Za-z0-9._-]+`, names no longer than 128 characters, and values no
longer than 255 characters. Any invalid hint rejects the complete set.

A pre-matching request validator in the voter-enrollment provider reads the raw
query of the `auth` and `registrations` authorization endpoints and rejects an
invalid hint set with HTTP 400 before Keycloak parses or stores it. It sees
duplicate parameters and malformed percent escapes that framework decoding would
otherwise discard, so callers that bypass the Voting Portal are held to the same
contract. Hint values never appear in the error response.

The validator covers the query string only. Hints delivered inside a signed
`request` object or a pushed authorization request are validated later, from the
stored client notes, where Keycloak has already applied its own additional
parameter limits — an over-limit set can therefore be truncated rather than
rejected on those paths. Step's Voting Portal uses neither, but a deployment that
introduces request objects or PAR should re-check this boundary.

### Stock registration flow

In each realm that uses Keycloak's stock registration form:

1. Open **Authentication** and duplicate or edit the active registration flow.
2. Add the **Sequent: Login hint registration prefill** execution.
3. Set its requirement to **Required**.
4. Place it before the execution that creates the registration user.
5. Bind the updated registration flow to the realm.

The action applies hints only while rendering the initial `GET` form. It
intersects them with declarative user-profile metadata and passes only managed,
writable attributes to the form. Submitted `POST` values always take precedence.

### Deferred registration flow

The **Deferred Registration User Profile Creation** execution has a
**Prefill Parameters Policy** setting:

| Value | Behavior |
| --- | --- |
| `IGNORE` | Default. Do not prefill fields from login hints. |
| `ACCEPT` | Prefill managed, writable fields on the initial `GET` form. |

Set `ACCEPT` only in realms where notification-link prefill is an approved
workflow. Password fields, unmanaged or read-only fields, hidden profile
attributes, and the configured verification-status attribute are never
prefilled. Redirect-to-registration flows retain the same authentication session
and therefore require no separate hint configuration.

### Realm template rollout

Update the source realm JSON files under `.devcontainer/keycloak/import/` so new
tenant and election-event realms receive the intended flow configuration. Then
upload the templates using the S3 provisioning process above. Existing realms
are not changed by replacing the default template: update or re-import their
authentication flow configuration separately and verify both direct enrollment
and login-to-registration redirects.

Treat every hint as untrusted, user-editable input. Prefill must not mark email,
phone, identity, eligibility, or other verification state as trusted. Do not log
hint values. Never place passwords, one-time passwords (OTPs), tokens, secrets,
government identifiers, or other inappropriate sensitive values in notification
URLs. URL encoding prevents query-structure injection but does not make values
confidential or authentic. Dynamic attributes with dots or dashes in their names
must be read with the Handlebars `lookup` helper; `attributes` is reserved for the
complete attribute map.

## Tally

### Discarded/Auditable Ballots

Discarded Ballots that for some reason are not included in the tally. Possible reasons:

- The voter was disabled.
- The voter was deleted.
- The ballot was cast outside the Voting Period.
- The voter is not authorized for the election of the ballot.
- The voter is not assigned to the area of the ballot.
- The ballot is from a previous revote (only the last vote counts). (Note, this is not counted as a discarded ballot yet).

### Eligible Voters

Eligible voters are voters that can vote. Voters not included here are disabled and deleted voters.

### Settings for large tallies

Optional environment variables of the worker. An invalid value is ignored and the default is used.

| Variable | Default | What it sets |
| --- | --- | --- |
| `WINDMILL_TALLY_PIPE_THREADS` | One per CPU | Threads that decode and count ballots and write the reports. |
| `WINDMILL_PDF_RENDER_THREADS` | One per CPU | Threads that render PDFs. Each may run a browser, so fewer threads need less memory. |
| `WINDMILL_RESULT_DOCUMENTS_UPLOAD_CONCURRENCY` | 64 | Result documents uploaded to S3 at the same time. |

## Memory allocator

On Linux with glibc the worker binary (`main`) uses jemalloc as its global
allocator, through the default `jemalloc` cargo feature. After a large task (a
tally, an import), jemalloc gradually returns the freed memory to the operating
system; with the glibc allocator the worker's resident memory stays at the peak
of its largest task. How soon it is returned depends on what the worker does
next, because by default jemalloc only does this while the worker allocates and
frees memory.

- No flag or environment variable is needed: `cargo run`, `cargo build` and the
  release images use it.
- macOS, musl and Windows builds keep the system allocator.
- To build a Linux worker with the system allocator, use
  `cargo build --no-default-features --features fips_full`.
- jemalloc runs with its default settings. It reads run-time options from
  `_RJEM_MALLOC_CONF` (not `MALLOC_CONF`). For example, with
  `_RJEM_MALLOC_CONF=background_thread:true` jemalloc's own threads return the
  memory, also while the worker is idle.
- `beat`, `harvest` and the other binaries keep the system allocator.

## Report document storage

Generated reports are stored in the private bucket by default, including previews,
manual-verification documents, activity logs, participation reports, ballot images
and electoral-results reports. Real ballot receipts remain public for voter downloads;
receipts containing declared voter-secret attributes remain private. Administrators
continue downloading private reports through the authenticated `fetchDocument`
action and its presigned URL. Email delivery attaches the generated file directly.
Explicit public results publications and support materials keep their own upload
behavior.

The public bucket permits anonymous `s3:GetObject` reads only. It does not grant
anonymous listing or uploads. Re-running MinIO configuration replaces the existing
public-bucket policy. S3 buckets provisioned separately need the equivalent policy.

### Existing report objects

Changing the upload policy does not move existing objects. Inventory public report
documents using authenticated administrative access, then copy each non-receipt
report into the private bucket and update its document row to `is_public = false`.
For an event document, the old object key is
`tenant-<tenant-id>/document-<document-id>/<name>` and the private key is
`tenant-<tenant-id>/event-<event-id>/document-<document-id>/<name>`. Verify the private
object and authenticated download before removing the public copy. Include
encrypted `.epdf` files and report previews. Preserve intended public assets and
ballot receipts that do not contain voter-secret attributes.

Treat pending manual-verification links contained in previously public files as
exposed. Invalidate those action tokens through the deployment's Keycloak procedure
and re-issue verification documents after migration. Deleting an object alone does
not revoke its token.

Run the configuration regression with
`python3 scripts/test_public_bucket_policy.py`. Report visibility is covered by
Windmill's `document_visibility` unit tests.
