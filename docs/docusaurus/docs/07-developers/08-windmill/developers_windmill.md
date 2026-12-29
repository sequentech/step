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

Harvest marks a receipt as a kiosk receipt when the voter's token was issued to
the `voting-portal-kiosk` client, and passes that to Windmill in the task's
`is_kiosk` argument. A kiosk receipt links to `KIOSK_VOTING_PORTAL_URL` when it
is set, otherwise to `VOTING_PORTAL_URL`, and always adds the `?kiosk` login
flag. Receipts for every other client link to `VOTING_PORTAL_URL`.

When the event's **Public ballot lookup** policy is enabled, every receipt,
kiosk receipts included, links to the public page on `VOTING_PORTAL_URL`,
without the `?kiosk` flag and with the ballot ID in the fragment. Voters open
that link on their own devices, which a kiosk hostname may refuse. See
[Public ballot lookup](../05-voting-portal/developers_voting-portal.md#public-ballot-lookup).

The `ballot_tracker_url` request and task fields remain so that current portal
requests and queued tasks stay compatible, but Windmill ignores them. A task
queued without `is_kiosk` gets a normal portal link. Receipt templates still
receive the `ballot_tracker_url` variable as a complete link. Existing deployed
and custom templates need no migration, and all PDF renderer backends receive
the same server-built link. Restart Windmill workers after updating the code or
these URL settings.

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

## Writing an electoral-log entry

The electoral log can't be edited or erased, so every entry follows the same
rules.

1. **Only after the change succeeds**, never before: an entry for a change
   that then failed would stay as a false record.
2. **A change in our database:** store the entry in
   `sequent_backend.electoral_log_outbox` in the change's own transaction
   (`store_event`), and dispatch it once that commits
   (`dispatch_log_events`). Both are saved or neither is.
3. **A change elsewhere** (Keycloak, VoterView, S3), or something with no
   transaction to share such as a refused vote: store the entry right after
   the change succeeds, in a transaction of its own (`record_log_event`).
   For a change saved in both, store the entry in our transaction and commit
   that one last (`commit_or_record_alone`): if it fails, the entry of the
   other half is recorded on its own.
4. **Nobody waits for the electoral log.** The outbox publishes in the
   background and keeps entries while RabbitMQ is down; while immudb is down,
   they wait in RabbitMQ's event queue. See
   [Cast vote events](#cast-vote-events) and
   [Electoral log queue](#electoral-log-queue).
5. **A failed entry doesn't leave the change half-done.** If the entry can't
   be stored after the change, run the steps the change still owes, then fail
   the request or task saying the change was made without its entry. Bulk
   tasks list it with their other failures and go on.
   A refused vote and a Datafix request are the exceptions: if the entry can't
   be stored, that is logged, and the voter still gets the refusal and Datafix
   its answer.
6. **Exception: secrets.** Showing or writing a secret attribute is logged
   before it happens, and refused if the entry fails.

The `*_event` methods of `ElectoralLog` sign an entry and return the event to
store. `ElectoralLog::new` signs with the election event's system key, and
`ElectoralLog::for_admin_user` with the admin's own key, which it generates the
first time, in the transaction it is given. Commit that key with the entry: the
dispatcher refuses an entry whose admin has no key. For some entries, such as
the edit of a voter, the event carries only the details, and the dispatcher
builds the entry and signs it with the system key.

A caller that already holds a database connection stores the entry through it.
The pool has no wait limit, so requests that each hold one connection while they
wait for another can block each other for good.

Three kinds of entry are written straight to the board instead, and their
writer waits for them:

- secret attributes, as rule 6 asks;
- the import and deletion of certificate authorities, after their commit. If
  the entry fails, that is logged and the change stays;
- the entries of an exported log, when its election event is imported. They are
  already signed.

The `electoral_log_append_coverage` test lists these writes and fails on any
other. Don't publish `enqueue_electoral_log_event` yourself either: an event
that was not stored first is lost while RabbitMQ is down.

A change has one entry, written after it. If the process stops between a
change made outside the database and its entry, the change is left without
one. Don't add an "about to" entry before a change to cover this.

## Electoral log queue

Keycloak and Windmill publish electoral log events to
`<ENV_SLUG>_electoral_log_event_queue`. The `electoral_log_batch_dispatcher`
beat task reads them in batches of `DEFAULT_SQL_BATCH_SIZE`, writes them to the
election event's board and acknowledges each event only after its board's
immudb transaction is committed.

One dispatcher run writes at a time per environment: a run holds a PostgreSQL
advisory lock for its duration, and runs started meanwhile, for example by the
next beat ticks or by another worker replica, return at once. The lock lives on
a connection of its own, so it is released when the run ends, fails or its
process dies. A run takes no new batch once `WINDMILL_ELECTORAL_LOG_RUN_BUDGET_SECS`
have passed and is abandoned 60 seconds later, so no delivery stays
unacknowledged long enough for RabbitMQ's `consumer_timeout` to close its
channel. The next run continues where it stopped. While events arrive faster
than they are written, the log lags behind and catches up afterwards. Batches
queued by an earlier version get at most half of a run, so a backlog of them
cannot keep new events from being read. Each holds up to
`DEFAULT_SQL_BATCH_SIZE` events, so they are written one at a time, with 10
sent ahead.

A batch that is not written within 30 seconds, for example because immudb
accepts connections but does not answer, is abandoned and ends the run. Its
deliveries are handled like those of a board that could not be written, so
none reaches the delivery limit. A write that still commits after it was
abandoned is found by its receipts, and its events are not written twice.

The dispatcher consumes the queue with a prefetch window of one batch.
Deliveries RabbitMQ sent ahead that a run did not take go back to the queue
when the run ends. Deliveries whose board could not be written stay
unacknowledged until then; once they fill the window, the run subscribes again
to read the events behind them. A delivery that has gone back to the queue 10
times is published again as a new message, before the quorum queue's delivery
limit drops it. Each board transaction writes up to
`WINDMILL_ELECTORAL_LOG_TX_MAX_ENTRIES` entries; every audit row and every
receipt is one entry, and immudb accepts at most 1,024 per transaction.

| Variable | Default | Meaning |
|-|-|-|
| `WINDMILL_ELECTORAL_LOG_RUN_BUDGET_SECS` | 120 | Time after which a run takes no new batch; at most 600 |
| `WINDMILL_ELECTORAL_LOG_TX_MAX_ENTRIES` | 1000 | Most entries per board transaction; at least 3, the entries of the largest delivery, and at most 1,024 |

Each run logs one `Electoral log dispatcher run` line per queue with the
deliveries read, acknowledged, dead-lettered and retained, its duration and
its rate.

Windmill queues its own entries ("internal" events) already signed. One is
stored only if:

- both of its signatures verify, the system one with the election event's
  protocol-manager key;
- its sender is that same key or, when the event names an admin as its signer
  (`admin_signer`), the key the vault holds for that admin;
- its statement belongs to the election event the queue entry names;
- its kind is one that its sender may sign. An admin signs what admins do:
  publishing ballots or results, key and tally ceremonies, tie decisions, the
  phone blacklist, messages to voters and changes to voters. The system signs
  votes, API requests and what a task does by itself. Either may open, pause or
  close voting;
- its `user_id` is the one its statement or its signer says, where the
  statement or the signer says one.

Its `election_id` and `ballot_id` are taken from the statement.

Known limit: the signatures cover the statement only, so an internal entry's
`username` and `area_id` are stored as queued, unverified. So is the `user_id`
of a message to a voter, and of the entries the system signs for a tally, a
reconciliation or a failed publication.

An admin's public key is announced in each election event's log ahead of their
first entry there, in an `AdminPublicKey` entry signed by the system. The
dispatcher writes it, with a delivery ID made from the tenant, the admin and the
key, so each log has it once.

An event that can never be written is copied to the durable
`<ENV_SLUG>_electoral_log_dead_letter_queue` and removed from the event queue.
This covers messages that cannot be decoded, internal entries that do not
verify, invalid tenant or election event IDs, election events that no longer exist or have no board, entries that
cannot be built, and entries with a value longer than its board column
(`statement_kind`, `user_id`, `election_id`, `area_id` or `ballot_id`). Windmill logs the reason as
`Moving electoral log event to the dead-letter queue`. Nothing consumes the
dead-letter queue: monitor its depth, and once the cause is fixed, move its
messages back to the event queue, for example with a RabbitMQ shovel.

When the Hasura or Keycloak database, the vault or immudb cannot be reached,
the affected events stay in the event queue and the next dispatcher run
retries them.

Each event is written with a receipt in the board's
`electoral_log_delivery_receipts` table, in the same immudb transaction as its
entries. The receipt's ID is derived from the message's AMQP correlation ID,
which Windmill and Keycloak set to the task ID and which stays the same when
RabbitMQ delivers the message again. An event that was written but not
acknowledged, for example because the worker stopped, is therefore not written
twice: the next run finds its receipt and only acknowledges it. A message
without a correlation ID, or a correlation ID reused for a different event, is
moved to the dead-letter queue. A batch queued by an earlier version that is
delivered again with other events, or another number of them, is also moved
there. Receipts are kept by each board, which is all a redelivery needs: it
carries the same message and resolves to the same board. Receipts are added to
existing boards on their next write; no migration is needed.

### Cast vote events

An accepted vote's signed `CastVote` is stored in
`sequent_backend.electoral_log_outbox` in the vote's own transaction. A
refused vote's `CastVoteError` is stored there in a transaction of its own,
after the vote was refused, and is delivered the same way. After the
commit, Harvest publishes it in the background on one confirmed channel per
process, and the vote's response does not wait for RabbitMQ. Once RabbitMQ
confirms an event, its row is deleted in a batch with the others confirmed
around the same time. The outbox row's ID is the message's correlation ID, so
an event published twice is written to the board once. Harvest and Windmill
deliver every other entry of the outbox the same way, and read the same
variables.

An event that is not confirmed is left in the outbox. That happens when
RabbitMQ is down, rejects it or does not confirm it in time, when the process
already has as many deliveries in flight as allowed, or when it stops before
the event is confirmed. The `relay_electoral_log_outbox` beat task publishes
such events, oldest first, in transactions of up to
`WINDMILL_ELECTORAL_LOG_RELAY_BATCH` rows, and deletes those RabbitMQ confirms.
A run stops at a batch of which none is confirmed, and the next run tries it
again.
While RabbitMQ is down, votes are still accepted and the outbox grows. The relay
logs `oldest_age_secs`, and warns when events wait longer than a relay run. It
does not run while RabbitMQ is down, so that warning cannot report an outage:
alert on Harvest's "some left for the relay" warning, or on the age of the
oldest row in `sequent_backend.electoral_log_outbox`.

Harvest logs its delivery counters every 10 seconds, when they changed.
`permits_exhausted`, `publish_failed` and `delete_dropped` count the events
left to the relay.

| Variable | Default | Read by | Meaning |
|-|-|-|-|
| `HARVEST_ELECTORAL_LOG_DELIVERY_PERMITS` | 512 | Harvest, Windmill | Most deliveries in flight per process (at most 65,536) |
| `HARVEST_ELECTORAL_LOG_DELIVERY_TIMEOUT_MS` | 5000 | Harvest, Windmill | Longest a delivery waits for RabbitMQ |
| `HARVEST_ELECTORAL_LOG_DELETE_FLUSH_MS` | 100 | Harvest, Windmill | Longest a confirmed row waits for its batch delete |
| `HARVEST_ELECTORAL_LOG_DELETE_FLUSH_MAX` | 512 | Harvest, Windmill | Most rows per delete |
| `HARVEST_ELECTORAL_LOG_DELETE_QUEUE` | 4096 | Harvest, Windmill | Most confirmed rows waiting to be deleted (at most 1,048,576) |
| `WINDMILL_ELECTORAL_LOG_RELAY_DELAY_SECS` | 15 | Windmill | Age before the relay publishes an event (at most 3,600) |
| `WINDMILL_ELECTORAL_LOG_RELAY_BATCH` | 1024 | Windmill | Most rows per relay transaction |
| `WINDMILL_ELECTORAL_LOG_RELAY_CONFIRM_WINDOW` | 512 | Windmill | Most relayed events waiting for their confirmation (at most 65,536) |
| `WINDMILL_ELECTORAL_LOG_RELAY_BUDGET_SECS` | 30 | Windmill | Longest a relay run publishes (at most 600) |

Values must be positive integers within the limits shown, and Harvest and
Windmill refuse to start otherwise. The delivery timeout plus the delete flush interval must not exceed
7.5 seconds, and the relay delay must be at least 15 seconds, so the relay
rarely publishes an event that is still being delivered.

Batches queued by earlier versions in `<ENV_SLUG>_electoral_log_batch_queue`
are drained by the same dispatcher and acknowledged once all of their events
are written. Workers started with `electoral_log_event_queue` or
`electoral_log_batch_queue` in their `consume -q` list consume
`electoral_log_beat_queue` instead, so Celery never acknowledges an electoral
log event that was not written. Existing deployment arguments need no change.
Do not run workers of an earlier version alongside, and do not route the
`process_electoral_log_events_batch` task to another queue: a worker that runs
it acknowledges the batch even when writing it fails.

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
