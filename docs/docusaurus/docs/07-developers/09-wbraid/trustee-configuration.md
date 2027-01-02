---
id: trustee-configuration
title: Wbraid trustee configuration
sidebar_label: Wbraid trustees
---

<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

The native `packages/trustee` runner uses the protocol and cryptography supplied
by `packages/wbraid`. Each trustee keeps a signing key and a share encryption
key locally. The administration portal registers both public keys.

Generate a new identity once, then print its public keys when registering it:

```sh
trustee generate --trustee-config trustee.toml
trustee public-keys --trustee-config trustee.toml
trustee start --trustee-config trustee.toml
```

Generation refuses to replace an existing file. Back up `trustee.toml` and the
runner's `message_store` directory. The runner does not generate replacement
keys when its configured identity is missing.

| Variable                                                       | Purpose                                                             |
| -------------------------------------------------------------- | ------------------------------------------------------------------- |
| `TRUSTEE_CONFIG_PATH`                                          | Local native keys file, unless supplied with `--trustee-config`     |
| `B4_URL`                                                       | Native board URL, unless supplied with `--b4-url`                   |
| `TRUSTEE_PLATFORM_URL`                                         | Full Hasura GraphQL endpoint; Compose defaults to `HASURA_ENDPOINT` |
| `TRUSTEE_NAME`, `TRUSTEE_PASSWORD`                             | Trustee's Keycloak account                                          |
| `TRUSTEE_KEYCLOAK_URL`, `TRUSTEE_KEYCLOAK_REALM`               | Tenant's authentication server and realm                            |
| `TRUSTEE_KEYCLOAK_CLIENT_ID`, `TRUSTEE_KEYCLOAK_CLIENT_SECRET` | Authentication client; omit the secret for a public client          |
| `LOG_LEVEL`                                                    | Runner tracing filter                                               |

Set an initial password for each trustee account and complete its required
profile fields and MFA enrollment through the tenant portal before starting
the unattended runner. Use the runner's `TRUSTEE_PASSWORD` as that password:
remote deployment configuration and the air-gap bundle generate one per trustee
in `.env`. The account must belong to the trustee group and its
`trustee` attribute must match `TRUSTEE_NAME`.

The runner discovers DKG and tally boards through the same public Hasura actions
as browser trustees, verifies signed configuration and message lineage, and
resumes its local protocol sessions. Set `TRUSTEE_PLATFORM_URL` to the full
GraphQL endpoint, including `/v1/graphql`: `http://localhost:8080/v1/graphql`
when running on the development host, or `http://graphql-engine:8080/v1/graphql`
inside the development Compose network. A separately hosted trustee can use the
production public endpoint. The runner sends fixed JSON requests using its
existing HTTP client; it needs no GraphQL client library or schema generation.
Set `B4_URL` to Harvest's board forward (see [Board access](#board-access)):
`http://harvest:8400/b4` inside the Compose network, or
`https://<admin-domain>/b4` for a trustee outside it.

## Board access

The board service (`b4v6`) is private. Trustees reach it only through Harvest at
`/b4/*`, which uses the trustee's bearer token:

| Route                                           | Access                                                             |
| ----------------------------------------------- | ------------------------------------------------------------------ |
| `GET /b4/boards/<board>/messages`               | Public, for verification                                           |
| `POST /b4/boards/<board>/messages/initiate`     | Trustee token with the `trustee-ceremony` role, assigned the board |
| `POST /b4/boards/<board>/messages/<id>/confirm` | Same                                                               |

Harvest does not forward the caller's `Authorization` header to b4. It reaches
b4 at `WBRAID_B4_URL`. Windmill creates boards and publishes messages directly
at `WBRAID_B4_URL` (`http://b4v6:3005`). Presigned S3 URLs are unchanged.

Pages read boards from the admin-portal origin, which needs no CORS. To let
verifier pages on other origins read `GET /b4/boards/<board>/messages`, set
Harvest's `HARVEST_B4_READ_ORIGINS`:

| Value                                            | Pages that may read boards                                               |
| ------------------------------------------------ | ------------------------------------------------------------------------ |
| unset or empty (default)                         | The admin portal only; no `Access-Control-Allow-Origin` header           |
| `https://verifier.example,https://other.example` | Those origins: Harvest echoes a listed `Origin` and sends `Vary: Origin` |
| `*`                                              | Any origin                                                               |

Board writes never allow other origins. Don't also set
`Access-Control-Allow-Origin` for `/b4/` on the ingress: browsers reject an
answer that carries the header twice.

Every deployment needs one forward rule on the admin-portal domain:

- `/b4/` goes to Harvest (`harvest:<HARVEST_PORT>`) with the `/b4/` prefix kept.
  Pass the `Authorization` header and the request body through unchanged, and
  allow bodies of at least 2 MB (b4's JSON request limit).
- Do not publish b4 or make it reachable from outside the private network.

The checked-in setups apply this rule as follows:

- **Development:** the admin portal's webpack dev server forwards `/b4/` to
  `http://${HARVEST_DOMAIN}`, or `http://harvest:8400` when `HARVEST_DOMAIN` is
  unset, as in the devcontainer. b4 keeps port 3005 for wbraid tooling and
  direct E2E reads.
- **Remote:** the `nginx-proxy` admin server block
  (`.devcontainer/nginx/default.conf.template`).
- **Air-gapped:** the admin portal's own nginx includes
  `.devcontainer/admin-portal-nginx/b4.conf` from `/etc/nginx/default.d/`.
- **Production:** configure the same rule on the ingress or web server that
  serves the admin-portal domain.

The nginx files resolve `harvest` through Docker's DNS on each request and
hardcode the Harvest port of their deployment (8000 remote, 8400 air-gapped);
change it there if you change `HARVEST_PORT`.

### Upgrading an existing deployment

- **Remote:** `configure-environment.sh` writes `.devcontainer/nginx/default.conf`
  only once, so add this block to the admin `server` block by hand, after
  `location /`, then restart `nginx-proxy`:

  ```nginx
  location /b4/ {
      resolver 127.0.0.11 valid=10s ipv6=off;
      set $harvest_upstream harvest:8000; # HARVEST_PORT
      if ($request_uri !~ "^/b4/") {
          return 404;
      }
      proxy_pass http://$harvest_upstream;
      proxy_set_header Host $host;
      proxy_set_header X-Real-IP $remote_addr;
      proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
      proxy_set_header X-Forwarded-Proto https;
      client_max_body_size 2m;
  }
  ```

- Unset `WBRAID_BOARD_PUBLIC_URL`, or set it to `/b4`. The admin portal's
  `WBRAID_BOARD_URL` must be on the portal's own origin: board writes carry an
  `Authorization` header, which on another origin triggers a CORS preflight
  that the forward does not answer.
- Native trustees must set `B4_URL` to the Harvest `/b4` URL
  (`https://<admin-domain>/b4` outside the network). The trustee image no longer
  falls back to `WBRAID_B4_URL` and fails at startup without `B4_URL`.
- Finish browser trustee ceremonies before upgrading. Browser session stores
  and backups are tied to the board URL, so sessions and backups made under the
  old absolute URL are not found, or are refused, under `/b4`. Native trustees
  are unaffected.
- Rebuild the admin-portal image, which now includes `/etc/nginx/default.d/`
  locations (`packages/default.conf`), before relying on the air-gapped forward.

## Development workspace

Both **backend** and **full** development modes start `trustee1` and `trustee2`
alongside `b4v6`, its PostgreSQL database, and its S3 storage. The board and trustee
watchers use locked release builds and share this checkout's
`packages/rust-local-target/docker-dev` build cache. Each trustee has a separate
`message_store` volume and uses its identity in `packages/trustee/dev/`.
These checked-in identities are development fixtures; generate private identities
for deployments.

Complete each trustee account's password, profile and MFA setup as described
above. Register **both** public keys from its configured identity in the
administration portal. The runner uses the tenant's `api-key-client` and discovers
only boards assigned to that trustee. A runner can start before enrollment and
retries authentication while the account is being configured.

`scripts/dev/step-dev mode` reads `.env.development` first and `.env` second.
Existing workspaces therefore inherit new settings without replacing local
overrides or secrets. Explicit local values still win: remove an obsolete
override or update it when migrating a workspace. The default
`WBRAID_S3_ENDPOINT_URL=http://localhost.localstack.cloud:4566` reaches the storage
through public loopback DNS from a browser and a network alias inside Compose.
No browser-host hosts-file change is needed. Older workspaces with an explicit
`http://localstack:4566` override must update it to this default.
The browser board URL defaults to `/b4` on the portal's own origin, which the
dev server forwards to Harvest.

The full and backend devcontainers forward ports **3002** (admin portal),
**3005** (board, for wbraid tooling and direct E2E reads), **4566** (storage),
**8080** (Hasura) and **8090** (Keycloak).
These ports must retain their local numbers; VS Code reports a conflict instead
of silently selecting another port. Use the local forwarded admin URL,
`http://localhost:3002/trustee`, when developing through a remote workspace.
An HTTPS preview URL also requires an HTTPS storage endpoint.

### Board message storage

`b4v6` keeps each message's row in `postgres-b4v6` and its body in the
`wbraid-messages` bucket of the `localstack` service. That service is MinIO,
not LocalStack: it keeps LocalStack's name, port **4566** and
`localhost.localstack.cloud` alias, and stores the bodies in the
`wbraid_storage` volume. Bodies therefore survive a restart of the service, a
stack recreation and a devcontainer rebuild, so a tally can run on a key
ceremony from an earlier session. `docker compose down -v` removes them together
with the board database. The `configure-localstack` step creates the bucket only
when it is missing. MinIO allows browsers' CORS requests from any origin, so no
CORS rules are applied.

LocalStack kept the bodies only until it restarted. A board written before that
can no longer be read: its tallies stop at their first step with
`failed to download S3 body: HTTP 404 Not Found`. Run a new key ceremony for
such an election event.

To switch an existing workspace, stop `b4v6`, replace the storage, then start
`b4v6` again with the new credentials. Each command runs only when the previous
one succeeded. From the checkout root:

```sh
compose() { docker compose --project-directory .devcontainer \
  --env-file .devcontainer/.env.development --env-file .devcontainer/.env \
  -f .devcontainer/docker-compose.yml --profile full "$@"; }
compose stop b4v6 &&
  compose up -d --no-deps --wait localstack &&
  compose up --no-deps configure-localstack &&
  compose up -d --no-deps b4v6
```

Replacing the storage drops the bodies LocalStack still holds. To keep them,
copy them into a volume while `b4v6` is stopped, and copy them back before it
starts again, so that no message is written in between. The copy is removed
only after it has been restored; if a step fails, `b4v6` stays stopped and the
copy stays, so the remaining steps can be run again:

```sh
network=$(docker inspect localstack --format '{{range $k, $v := .NetworkSettings.Networks}}{{$k}}{{end}}')
s3() { docker run --rm --network "$network" -v wbraid_localstack_copy:/copy \
  -e AWS_DEFAULT_REGION=us-east-1 -e AWS_ENDPOINT_URL=http://localstack:4566 "$@"; }
compose stop b4v6 &&
  s3 -e AWS_ACCESS_KEY_ID=test -e AWS_SECRET_ACCESS_KEY=test \
    amazon/aws-cli s3 sync s3://wbraid-messages /copy &&
  compose up -d --no-deps --wait localstack &&
  compose up --no-deps configure-localstack &&
  s3 -e AWS_ACCESS_KEY_ID=wbraid-dev -e AWS_SECRET_ACCESS_KEY=wbraid-dev-storage \
    amazon/aws-cli s3 sync /copy s3://wbraid-messages &&
  docker volume rm wbraid_localstack_copy &&
  compose up -d --no-deps b4v6
```

### Browser trustee accounts

The default development realm includes `trustee1-wbraid` and `trustee2-wbraid`,
whose `trustee` attributes match their usernames. They belong to the trustee
group and are separate from the native runners' `trustee1` and `trustee2` accounts.
The backend/full post-create setup provisions their initial passwords. To apply
the same setup to an existing realm, run from the checkout root:

```sh
scripts/dev/step-dev browser_trustees
```

When initial password settings are unset or empty, the passwords default to
`trustee1-wbraid` and `trustee2-wbraid`, respectively. Override them with
`BROWSER_TRUSTEE1_PASSWORD` and `BROWSER_TRUSTEE2_PASSWORD` in `.devcontainer/.env`
or the command's environment. Process environment values take precedence over
the file settings. Setup preserves existing passwords, MFA credentials, profile
fields and unrelated attributes. Accounts without MFA receive a synthetic email OTP enrollment marker;
existing MFA methods are preserved. Setup enables message OTP test mode in the
default development tenant because the dummy sender suppresses email content.
Sign in using code **123456** on the email OTP page.
`BROWSER_TRUSTEE_OTP_CODE` overrides this synthetic code. The command leaves
other tenants and the checked-in realm's authentication policy unchanged.

Use a separate browser profile for each account. Generate keys on `/trustee`,
back them up, and register **both public keys** under the corresponding
`trustee1-wbraid` or `trustee2-wbraid` name in **Settings → Trustees** before creating
the ceremony. Select those trustees when creating it. For an existing ceremony,
import its original keys or browser backup instead of generating another identity.
The account's `trustee` claim, rather than its username or loaded public keys,
selects the assigned boards. **Boards assigned to** must show the selected trustee
name; sign out and back in after changing account attributes.

If a configuration was posted but no board appears, verify the account's claim
matches a selected trustee and the ceremony is still **IN_PROGRESS**. Discovery
uses the dashboard's **Platform URL** (`HASURA_URL`); the **Board service URL** is
used after discovery. Click **Refresh boards**, then **Start browser trustee**.

To apply only the crypto service changes to an existing workspace, after checking
its local settings and trustee enrollment, run from the checkout root:

```sh
docker compose --project-directory .devcontainer \
  --env-file .devcontainer/.env.development --env-file .devcontainer/.env \
  -f .devcontainer/docker-compose.yml --profile full up -d --build --no-deps \
  postgres-b4v6 localstack configure-localstack b4v6 trustee1 trustee2
```

This scopes recreation to the listed services and leaves the editor container
running. Start them with existing Hasura, Harvest and Keycloak services available.
Generate a new key ceremony using the registered wbraid identities; legacy
ceremonies and trustee session stores use incompatible protocol data.

For a disposable end-to-end check that does not alter the workspace's services:

```sh
scripts/e2e/run.sh
scripts/e2e/run-browser-trustees.sh
```

The native journeys cover automatic and manual key ceremonies and tallies,
voting, ballot tracking, public verification and election archive import. The
browser journeys exercise both ceremony policies with real Chromium trustees.
Each launcher owns and cleans up its own Compose project and volumes.

## Manual custody proofs

The portal calls the reusable request a **Custody file** and downloads it as
`<trustee>-custody.json`. A manually generated **Signed custody proof** downloads
as `<trustee>-signed-custody-proof.json`. Files saved under the previous
`*-custody-request.json` and `*-custody-proof.json` names remain accepted; uploads
are checked by their contents. Keep the custody file for future manual tallies.

For a server trustee, **Download Custody File** in the key-ceremony wizard saves
`<trustee>-custody.json`. The operator saves it and uploads that same file
to confirm custody. Upload it again when authorizing a manual tally. The running
trustee fetches the requested work and creates the signed proof automatically;
no shell access or command is needed.

A file upload queues work only. The portal waits for the result, then submits it
through the existing `confirm_key_custody` or `authorize_tally_custody` action.
Additional staff signatures remain required when the event's signing policy
requires them, and bind the hash of the actual proof. Server action results do
not advance ceremony status or consume staff approvals.

The file is public metadata, not a backup of private keys or protocol state. A
proof demonstrates control of the trustee's signing key for the named tenant,
event, key ceremony and optional tally session. It does not demonstrate a backup
exists or that the runner can recover its recorded DKG state. Operators must
still back up both the runner's keys and its private protocol store.

For an offline trustee, produce and upload a signed proof as before:

```sh
trustee attest --request trustee1-custody.json --trustee-config trustee.toml --output signed-custody-proof.json
```

For tally authorization add `--tally-session-id <tally UUID>`. Offline and browser
proof files remain accepted directly by both upload steps. Reusing the saved
public file asks the server for a proof of the current tally; reusing an old
signed proof cannot authorize another tally.

### Trustee event updates

Server trustees poll the `trustee_event_updates: jsonb!` Hasura query. Harvest's
`GET /trustee/event-updates` returns assigned `boards` and pending `actions` in
one authenticated response. Each action has an opaque `id`, a typed `kind`, and
its payload. `CREATE_CUSTODY_PROOF` carries the canonical `request`. Native
trustees skip unknown kinds, so more action types can be introduced without
breaking older runners. If the query field is absent during an upgrade, discovery
falls back to `list_trustee_boards`; queued proof work needs the new runner and API.

The portal calls `request_server_custody(object: jsonb!): jsonb!`, forwarded to
`POST /trustee/request-server-custody`. Input names `election_event_id`, exactly
one of `keys_ceremony_id` or `tally_session_id`, and the uploaded
`custody_request_json`. Optional `retry_policy` defaults to `KEEP`;
`RETRY_FAILED` starts a new action after failure. Replies have `status` `PENDING`,
`READY` with `custody_proof_json`, or `FAILED` with `detail`. The first upload
requests a failed-action retry; subsequent polls keep the same action. The portal
stops waiting after two minutes, including stalled network requests, leaving
pending work available for a later upload. It cancels polling and in-flight HTTP
requests when navigating away.

The runner submits `submit_trustee_action_result(result: jsonb!)`, forwarded to
`POST /trustee/action-result`, and requires an explicit `{accepted: true}` before
settling delivery. A result includes the action `id`, canonical `request`, and
`status` `READY` with `custody_proof_json` or `FAILED` with `detail`. Pending work
is replayed until acknowledged. Repeated identical results are accepted; stale
IDs, changed scope, invalid signatures and changed completed results are refused.
Unknown action kinds are left pending for a compatible runner.

All three actions use the `trustee-ceremony` role and trustee JWT claim. Harvest
rebuilds scope from the tenant's stored, signed DKG configuration, checks committee
membership and current ceremony lifecycle, and validates uploaded files against
that scope. The current tally ID is assigned by the platform, never taken from
the saved file. Work and results are stored as JSON strings in existing ceremony
annotations, under `trustee:server-custody:<trustee UUID>`, with a unique action ID
and requesting user. No database migration is needed. A cancelled or inactive
ceremony does not deliver pending work and cannot accept its result. Unreadable
imported action metadata is skipped during discovery so it cannot halt other
boards; a validated current file can replace it with fresh work.

The ballot context is the signed configuration's immutable decimal identifier.
Export/import can remap platform UUIDs and board names while preserving signed
canonical messages and that cryptographic identifier. The same rule applies to
archived tally identifiers: `WasmVerifier.tallyIdentifier` verifies the trusted
signed Ballots statement against its configuration and returns its original
identifier. A copied platform row's UUID is not a cryptographic trust anchor.

## Sealed keys

A runner started with `TRUSTEE_KEYS_CUSTODY=HSM_SEALED` keeps no keys file. The
keys of each keys ceremony are sealed under the trustee's own AES-256 data key,
which stays in the HSM service (`hsm-service`), and the platform stores only the
sealed file. The default, `SELF_HELD`, is the runner described above.

| Variable                                                                  | Purpose                                                                             |
| ------------------------------------------------------------------------- | ----------------------------------------------------------------------------------- |
| `TRUSTEE_KEYS_CUSTODY`                                                    | `HSM_SEALED`, or `SELF_HELD` (the default)                                          |
| `TRUSTEE_KEYCLOAK_URL`                                                    | Keycloak over HTTPS; if `TRUSTEE_KEYCLOAK_CA_FILE` is set, only its CAs are trusted |
| `TRUSTEE_KEYCLOAK_CLIENT_ID`                                              | The runner's own confidential client, signed in with client credentials             |
| `TRUSTEE_KEYCLOAK_CLIENT_SECRET` or `TRUSTEE_KEYCLOAK_CLIENT_SECRET_FILE` | That client's secret                                                                |
| `TRUSTEE_HSM_URL`                                                         | The HSM service's HTTPS origin, without a path                                      |
| `TRUSTEE_HSM_CA_FILE`                                                     | The only CAs trusted for the HSM service                                            |
| `TRUSTEE_HSM_CLIENT_CERT_FILE`                                            | The runner's mTLS client certificate                                                |
| `TRUSTEE_HSM_CLIENT_KEY_FILE`                                             | The runner's mTLS client key                                                        |
| `TRUSTEE_KEYS_MAX_HOLD_SECONDS`                                           | How long keys opened for a tally are held; 86400 by default                         |

`TRUSTEE_NAME`, `TRUSTEE_KEYCLOAK_REALM`, `TRUSTEE_PLATFORM_URL` and `B4_URL` are
set as above; the name must be 1 to 64 bytes, without `/`, `#`, `*` or control
characters. A sealed runner refuses `TRUSTEE_PASSWORD`, `TRUSTEE_PASSWORD_FILE`,
`TRUSTEE_OTP_FILE`, `TRUSTEE_CONFIG_PATH` and `--trustee-config`, and writes no
keys file.

The trustee image's command starts a sealed runner with
`trustee start --b4-url "$B4_URL"`, and no keys file. It does so for any
`TRUSTEE_KEYS_CUSTODY` but `SELF_HELD`; `trustee start` then refuses a value it
does not know.

The runner's client has a service account with the trustee's `trustee` and
`tenant-id` claims and the `trustee-ceremony` and `trustee-keys-register`
roles. The HSM service's policy lists each runner's certificate as a
`trustee-server` caller, the `trustee-keys/*` key rule, and the tenant's
Keycloak realm as the members' token issuer.

1. **Registration.** At start the runner makes a fresh identity and registers
   its public keys with `register_trustee_keys`, forwarded to
   `POST /trustee/register-keys`. A new name becomes a sealed trustee. A sealed
   trustee's keys are replaced, unless a keys ceremony that is started or in
   progress lists it and has not sealed its keys yet (`TRUSTEE_KEYS_IN_USE`; the
   runner registers again on each cycle). A trustee that holds its own keys
   becomes a sealed one, unless a keys ceremony that has not failed or been
   cancelled lists it (`TRUSTEE_CUSTODY_CONFLICT`).
2. **Seal.** A keys ceremony with a sealed trustee runs manually. Once the
   runner has its keys for the ceremony, Windmill queues a `SEAL_TRUSTEE_KEYS`
   action. The runner has the HSM service seal them and answers with the sealed
   file, which Windmill keeps in the vault and marks on the ceremony as
   `trustee:sealed-keys:<trustee UUID>`. The runner then registers its next
   identity and forgets the keys it sealed. A runner that restarts before it
   has sealed a ceremony's keys loses them: its board halts with
   `TRUSTEE_KEYS_LOST`, the ceremony fails with `TRUSTEE_HALTED`, and a new keys
   ceremony is needed.
3. **Download.** For a sealed trustee, `get_custody_request` returns the sealed
   file instead of the custody file, or `sealed-keys-pending` until it is
   sealed. The file is JSON in the `sequent-trustee-keys-v1` format: the
   tenant, election event, trustee and keys ceremony it was sealed for, the
   trustee's data key (`key_id`, `trustee-keys/<tenant>/<trustee>`, and
   `key_version`), `sealed_at`, and the sealed keys in `sealed`. A member
   downloads it and keeps two copies, as the
   [key ceremony tutorial](../../02-election_managers/01-tutorials/10-admin_portal_tutorials_key-ceremony.md#custody-files-opened-by-the-hsm)
   describes.
4. **Upload.** `request_server_custody` takes the file as
   `sealed_trustee_keys_json`, for a custody check or a tally, and needs a step-up
   sign-in of the member with the second factor (`acr` `gold-mfa`, gold's level), in
   the Admin Portal's client, with the `trustee-keys` scope's
   `sequent-trustee-keys` audience, at most five minutes old. Without one it
   refuses with `trustee-keys-step-up-required` and the portal has the member
   sign in again. Each step-up sign-in serves one upload that opens the keys:
   that upload spends it, and the next one needs a new sign-in, while polling
   the same upload spends nothing. A file sealed for another tenant, election
   event, trustee or keys ceremony is refused with `trustee-keys-wrong-file`,
   and a sealed file for a trustee that holds its own keys, or a custody file
   for a sealed one, with `trustee-keys-custody-mismatch`. Windmill hands the
   member's token to the runner in an `OPEN_TRUSTEE_KEYS` action, which
   expires with the step-up.
5. **Open.** The runner checks that the request, the file and the token name
   the same tenant, election event, keys ceremony and trustee, and asks the HSM
   service to open the file; the service checks the member's token again. A
   custody check attests and forgets the keys at once. A tally holds them for
   its tally session, until its boards are done or the hold time is over. The
   runner reports a failed open as `SIGN_IN_AGAIN`, `FILE_REFUSED`,
   `FILE_DAMAGED`, `KEYS_NOT_HELD` or `HSM_UNAVAILABLE`, and the portal tells
   the member what to do.

The runner holds opened keys only in its memory. It does not log them or the
member's token, and does not write either to disk.

In development, `scripts/e2e/run-server-custody.sh --sealed` runs two sealed
runners against the HSM service on SoftHSM; set `STEP_E2E_HSM_SERVICE_BIN` to an
`hsm-service` binary. It registers the runners, runs a keys ceremony, downloads
both sealed files and refuses an upload without a step-up. Then a member of
each trustee uploads the trustee's file in the Admin Portal with a fresh
sign-in, and both trustees confirm custody, which completes the ceremony.
`STEP_E2E_SERVER_CUSTODY_VIDEO=<trustee>` records the browser of that trustee's
member.

## Election event archives

The protocol recovery described here applies to wbraid archives. Pre-wbraid
bulletin-board CSVs contain artifacts from the earlier protocol and cannot be
converted into or resumed as wbraid ceremonies. Keep those original archives
and their matching verifier when recovering or auditing historical ceremonies.

Configuration-only exports can be imported as new events. Publication-only and
activity-log-only archives also work without including native manager secrets
or ceremony state. Older selective archives that inadvertently contain unused
native manager keys remain importable; those keys are ignored. Activity logs
use `sequent-electoral-log-export-v2` to name the main event board explicitly
and preserve independent election audit boards as well as continuation history.
Import verifies every recorded continuation against the earlier archived log's
identity and checkpoint. Legacy linear V1 archives retain their existing checks;
older V1 exports containing several open boards are recognized and recovered.

Select **Bulletin Board** to preserve native DKG configurations, canonical signed
messages, board relationships and the required manager keys. Select **Tally** as
well to preserve tally sessions and results; tally data requires the bulletin
boards. These archives are password encrypted. Import rejects native archives
that omit the manager-key file or any declared DKG board's manager key, or supply
a private manager key that does not match that board's signed configuration.

Import creates a copied election event with new platform IDs. Signed protocol
messages and their original cryptographic configuration identifier remain
unchanged. Ballot publications are unpublished and must be published explicitly.
The copy starts with a fresh ballot box: the archive preserves tally transcripts
and results, rather than restoring accepted ballots, revote history or voter
receipts into a running election.

For a copied manual event, start a tally and upload the original custody file
saved during the key ceremony. Import preserves that file's source scope, bound
to the unchanged signed DKG configuration. Repeated imports preserve earlier
source scopes too. The key ceremony's `annotations` field stores this history under
`protocol:imported-ceremony-origins`: a `configuration_hash` and a `scopes` array
of source `tenant_id`, `election_event_id` and `keys_ceremony_id` values.
The trustee's name and both public keys must still match the
current ceremony. Uploading queues a fresh proof scoped to the imported event
and active tally, followed by the existing human authorization and signing gate.
Proofs from the original event or another tally are rejected. The tally screen
has no custody-file download; trustees must bring their saved file. For copies
imported before source scopes were preserved, reimport the original event archive
to use the original custody files.

This does not reach sealed trustees (`HSM_SEALED`). A sealed file opens only
for the tenant, election event, trustee and keys ceremony it was sealed for,
and an import neither copies the vault's sealed files nor seals the keys again.
In a copied event, such a trustee's download stays `sealed-keys-pending`, and
an upload of the original sealed file is refused with `trustee-keys-wrong-file`.
A copied event whose keys ceremony has sealed trustees needs a new keys
ceremony before it can be tallied.

An event archive does not include native trustee private identities or their
local runner state. An imported parent board reuses the trustee's original local
DKG observations by the signed configuration's immutable ID. The runner still
checks the copied transcript against those observations and rejects rewrites or
missing local records. Back up each trustee's private configuration and runner data
separately. Browser trustees retain their existing private-key import/export and
session backup controls; restoring a browser identity requires its original keys.

Reopening a copied DKG ceremony also checks the original local observations and
the predicates of messages already staged by that trustee. An unfinished DKG can
continue when the archive contains those messages. If an original handoff is
missing from the archive, the runner halts before generating another artifact
for that slot; a staged publish handle from the original board cannot be reused
on the copied board. Finish that handoff on the original board and export again.

## Browser trustees

The administration portal's `/trustee` screen runs the supplied wbraid protocol
in WebAssembly. Sign in with the trustee account, then choose **Generate browser
keys**, or **Import private keys** to use an existing native `trustee.toml`.
Legacy browser configurations and protocol stores use incompatible crypto; generate
a new native identity and run a new key ceremony for those elections.
Downloads include the trustee name: for example, `trustee1-private-keys.toml`,
`trustee1-browser-sessions.json` and `trustee1-signed-custody-proof.json`. The ceremony
wizard also prefixes custody filenames with the trustee name.
Download and privately back up the keys. Register both displayed public keys for
this trustee before starting its key ceremony. The account's `trustee` attribute
must match the registered trustee name.

Set the browser-reachable board service URL and select **Start browser trustee**.
The page discovers only boards assigned to the authenticated trustee. It drives
key generation and, later, mixing and decryption over each tally's DKG parent.
Keep the page open during participation. **Stop browser trustee** stops polling;
**Lock keys** removes the identity from the page's memory. A page reload requires
importing the keys again. Private keys are never sent to Harvest or the board.

Session commitments and staged-message records persist in IndexedDB, scoped to
both the board service and signing identity. Reloading the same browser resumes
these records. **Back up browser sessions** exports the keys and all recorded
sessions together; keep this JSON file private. **Restore browser backup** restores
them into a fresh browser. A keys file alone is insufficient to restore a tally
participant in a different browser: the recorded DKG commitments must survive.
A Web Lock prevents two tabs in the same browser from running the same identity.

After importing keys or restoring a backup, **Local session history** shows the
readable history-record and own-post counts for known boards, including the DKG
parents of assigned tallies. The **Session entries** collection starts collapsed;
expand it to show all board entries, their counts, database names and parent-history
warnings. The section heading and refresh controls remain visible.
**Refresh boards** includes current assignments;
**Refresh local history** rereads their local stores while the runner is stopped.
Counts also refresh after each participation cycle. The displayed browser origin,
board service URL and database name identify the storage the loaded trustee uses.
Use the same literal board URL when resuming: `/b4` and an absolute URL select
different stores even when they reach the same server. Empty parent history is
flagged, and storage decoding failures appear as errors rather than zero counts.
Nonzero counts confirm readable records, not a completed or valid ceremony;
normal protocol verification still runs. Imported elections can also reuse the
original DKG board's history. Restoring history does not reopen a failed tally;
start a new tally session after recovery.

Do not clear browser storage or run the same identity in another browser or native
runner during a ceremony. Native SQLite stores and browser IndexedDB stores are distinct; a
native keys file can enroll a browser participant before DKG, but moving an active
native participant to a browser requires its protocol state as well.

For manual key or tally custody, load the original keys, click **Start browser trustee**
and keep `/trustee` open. In another tab, download and upload the
custody file in the ceremony wizard. The browser polls
`trustee_event_updates`, signs the queued request locally with its exact ceremony
and tally scope, and acknowledges it through `submit_trustee_action_result`.
The wizard then verifies the proof and retains the explicit human confirmation
and any required certificate signing. Private keys never leave the browser.

Alternatively, stop the runner and select
**Advanced → Generate signed custody proof manually**. Choose the custody file.
For a tally restore, enter the active tally session's UUID
in **Tally session ID** before creating the proof. The trustee's tally wizard
displays the selectable ID before custody confirmation and on its status step.
The saved custody file omits that UUID so it can be reused: leaving the field
blank creates
a key-ceremony proof, which the tally rejects. Upload the downloaded
`signed-custody-proof.json` to the wizard. The proof contains only
public metadata and a signature, and the platform checks its ceremony and tally
scope. The browser rejects requests for another trustee or either wrong public key.

Production browser participation requires HTTPS, WebAssembly threads, IndexedDB,
the Web Locks API, and cross-origin isolation. The admin image serves COOP `same-origin` and COEP
`require-corp` headers on documents and worker assets; preserve them at the ingress.
The browser reaches the board through the admin domain's `/b4/` forward
([Board access](#board-access)), so the board needs no CORS configuration. The
presigned S3 URLs must be reachable by the browser, use HTTPS in production, and
permit the portal origin through CORS. Configure:

| Setting                  | Purpose                                                                                                                |
| ------------------------ | ---------------------------------------------------------------------------------------------------------------------- |
| Admin `WBRAID_BOARD_URL` | Board URL for the browser; defaults to `/b4` on the portal origin; Compose reads `WBRAID_BOARD_PUBLIC_URL`             |
| Admin `HASURA_URL`       | Public GraphQL endpoint used for assigned-board discovery and halt reports; locally `http://localhost:8080/v1/graphql` |

The displayed **Platform URL** is `HASURA_URL`. Browser trustees use the
`trustee_event_updates` query, `submit_trustee_action_result` mutation and
`report_trustee_board` mutation with their bearer
token and the `trustee-ceremony` role. Hasura forwards those calls internally to
Harvest, which independently verifies the JWT, tenant, trustee identity and
assigned board. Apart from the `/b4/` forward, Harvest remains private and needs
no browser-facing URL or CORS configuration. Server trustees use `trustee_event_updates` for discovery and pending work, and
`report_trustee_board` for halts, with the same bearer token and role through
`TRUSTEE_PLATFORM_URL`. Both require an explicit successful report
acknowledgement before clearing a pending halt.

## Building and validating browser trustees

From the checkout root, use the pinned devenv toolchain:

```sh
devenv shell -- bash -c 'packages/protocol-board/scripts/build-browser.sh'
devenv shell -- bash -c 'cd packages && yarn install'
```

The build uses wbraid's atomics configuration and this checkout's
`packages/rust-local-target/browser-trustee` directory. It packs the bindings and
worker modules into `admin-portal/rust/wbraid-trustee-0.1.0.tgz`; commit the rebuilt
package and Yarn lockfile with source changes. Portal postinstall copies it to
`public/wbraid-trustee`, preserving worker module URLs for node-only frontend
images. Ordinary portal builds consume this vendored package.

```sh
scripts/e2e/run-browser-trustees.sh
```

This disposable journey stops its own native trustees and runs two real Chromium
participants. It verifies manual DKG, browser custody proofs, reload from local
session records, restoration into a fresh browser, a cast vote, and a complete
native tally with an independently checked result. The same browser participants
then complete automatic DKG and tally without manual custody confirmations, with
ballot publication, voting admission, revotes and grace-period checks. Reports are in
`.cache/backend-e2e/<project>/browser-journey.json`. `--skip-images --skip-build`
reuses prebuilt backend fixtures; browser bindings must already match the source.
The runner cleans up only its own stack and controller.

```sh
scripts/e2e/run-server-custody.sh
```

This separate disposable journey keeps the native trustee daemons running and
opens the production administration portal in Chromium. Each trustee logs in,
downloads its custody file, saves two copies, rejects an incorrect file,
and uploads the original to confirm key custody. The same saved file authorizes
a subsequent manual tally without a server command. The journey also checks
that pending custody blocks ballot publication, proofs cannot be replayed across
ceremonies, votes produce the expected result, and an anonymous WASM observer
verifies the public transcripts with invalid-anchor and truncated-transcript
controls. Reports, saved files and screenshots are in
`.cache/backend-e2e/<project>/`. The launcher builds the production portal;
`--skip-ui-build` reuses it, and `--skip-images --skip-build` reuse backend
fixtures. It restores synthetic OTP settings after browser login and cleans up
only its own stack and controller.

[Public ceremony and tally verification](./public-verification.md) describes
the independent native and browser verifier, public exports, trust anchors and
the distinction between ballot tracking and tally-input inclusion.

For the board database connection, see [native PostgreSQL TLS](./postgresql-tls.md).
