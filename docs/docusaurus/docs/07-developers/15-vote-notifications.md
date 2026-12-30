---
id: vote_notifications
title: Vote notifications
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

A tenant can tell a system outside the platform that a voter has finished
voting. Windmill sends a signed HTTP request, once per voter, when the voter
has cast every ballot available to them in an election event. The
receiver's endpoint and the names it expects in the token are settings of
the tenant, and apply to every election event of the tenant.

The browser redirect at the end of voting is best effort, because the voter
can close the tab before it happens. A notification does not depend on the
browser: every vote cast while the tenant has notifications is stored with a
pending notification, which is followed until the voter's notification is
delivered, refused or given up (see [Delivery guarantee](#delivery-guarantee)). The
[reconciliation](#reconciliation) lists every voter with what became of their
notification.

## Settings

Notifications are off unless the tenant has a `vote_notification` key in
its `settings` (`sequent_backend.tenant.settings`). Its value is a JSON
object, or the same JSON written as a string:

```json
{
  "retry_window_secs": 86400,
  "keys": [
    {"kid": "2026-01", "alg": "RS256", "active_from": "2026-01-01T00:00:00Z"}
  ],
  "webhook": {
    "endpoint": "https://example.org/vote-notifications",
    "issuer": "voting",
    "audience": "receiver"
  }
}
```

| Field | Meaning |
|---|---|
| `retry_window_secs` | How long a notification is retried, counted from its vote. Default 86,400 (24 hours), at most 10 years. |
| `keys` | The signing keys, without their private part (see [Keys](#keys)). |
| `webhook.endpoint` | Where notifications are posted. |
| `webhook.issuer` | The `iss` claim: a name agreed with the receiver, not the realm's URL. |
| `webhook.audience` | The `aud` claim. |
| `webhook.retryable_unauthorized_codes` | Optional. The `code`s of the `401` answers that are sent again, for example `["bad_signature", "signature_expired"]`. Without it every `401` is sent again. |
| `webhook.trusted_certificates` | Optional. One or more certificates in PEM that the endpoint is trusted with, besides the public certificate authorities. For an endpoint whose certificate is self-signed or issued by a private authority. |

Unknown fields are refused. There is one configuration per tenant: it
applies to every election event of the tenant, and so do its
[keys](#keys).

The settings are in the tenant's `settings` because voters cannot read
them. They are not in the election event's annotations, because those are
copied into the ballot styles the election event publishes, which voters
download, nor in its presentation, which voters can read.

An endpoint is verified like any HTTPS server: its certificate must be valid
for the endpoint's host and issued by an authority the platform trusts.
Verification cannot be turned off. For an endpoint with a self-signed
certificate, put that certificate in `webhook.trusted_certificates`, with
its line breaks written as `\n` in the JSON. The certificate must still name
the endpoint's host or IP address, and only this tenant's notifications
trust it.

To turn notifications on, import the keys first (see [Keys](#keys)), then
add `vote_notification` to the tenant's settings without replacing their
other entries, for example:

```sql
UPDATE sequent_backend.tenant
SET settings = coalesce(settings, '{}') || jsonb_build_object('vote_notification', '{…}'::jsonb)
WHERE id = '<tenant>';
```

To turn them off, remove the entry (`settings - 'vote_notification'`). Votes
read the settings when they are cast, so either change applies to the next
vote of every election event of the tenant.

The Windmill beat must run: it schedules the review that sends the
notifications to be sent again, and those whose task was lost (see
[How it works](#how-it-works)).

## The request

Each notification is a `POST` to the endpoint with `Content-Type:
application/jose`. The body is a compact JWS signed with `RS256`,
with the key's `kid` in its header and these claims:

| Claim | Value |
|---|---|
| `iss`, `aud` | From the settings. |
| `iat`, `exp` | When the request was signed, and 300 seconds later. |
| `jti`, `notification_id` | The notification's ID. It is made of the election event and the voter, so it is the same on every attempt, on a repeat and in the reconciliation. |
| `election_event_id` | The election event. |
| `realm` | The election event's Keycloak realm. |
| `voter_id` | The voter's username. |
| `voted_at` | When the vote that completed the voter was cast, in UTC. |

The request never carries the area, the ballot, its content or its tracker.

| Answer | Effect |
|---|---|
| `2xx` | Delivered. Final. |
| `429`, `5xx` | Sent again after the backoff (see [How it works](#how-it-works)), or after the `Retry-After` of a `429`, given as a number of seconds, when it is longer (an HTTP date is ignored). |
| `401` | Sent again after the backoff, since the next attempt is signed again. With `webhook.retryable_unauthorized_codes`, only when the answer's `code` is in the list; a `401` with another code, or with none, is then final, and an empty list makes every `401` final. |
| Any other `4xx` | Failed. Final, not sent again. |

A JSON answer can carry a `code`, which is logged with the attempt. A
network error or a timeout (10 seconds) is retried with the backoff.
Redirects are not followed. A delay the receiver asks for is capped at 15
minutes. The request is signed again for every attempt.

The receiver must accept repeats, by `notification_id`: the same notification
can arrive more than once.

## How it works

1. **The vote.** When the vote's tenant has the settings, a vote is
   stored with a pending notification ([the state](#the-state)), in the
   same `INSERT` as the vote. Once the transaction is committed the
   `notify_voter` task is sent for the voter. A refused vote stores nothing
   and sends nothing. The vote stands whatever happens to the task.
2. **The decision.** The task decides for the voter, not for the vote, and
   one decision per voter runs at a time: it holds a lock of the voter
   (a PostgreSQL transaction advisory lock) while it reads all the voter's
   committed votes. When none is pending there is nothing to do. When the
   voter was notified of already (a vote of theirs is `delivered` or
   `failed`), or has ballots left ([when a voter has cast all their
   ballots](#when-a-voter-has-cast-all-their-ballots)), their pending votes
   are cleared. Otherwise one pending vote, the carrier, is claimed for the
   notification and the others are cleared. The carrier is the pending vote
   that is already being sent or is to be sent again, or else the newest
   pending vote. So a voter is notified of once, whatever the order their
   votes are committed in and their tasks run.
3. **The request.** The claim moves the carrier's next attempt 2 minutes
   ahead, and the lock is released. The task builds the request, signs it,
   sends it outside any transaction and reads the answer. Meanwhile other
   decisions for the voter find the carrier not due and leave it.
4. **The outcome.** The task writes it on the carrier, as long as the claim
   is still the one it took: `delivered`, `failed`, or `pending` with the
   time of the next attempt.
5. **Retries.** The next attempt is due after a delay as long as the
   notification's age (from the vote that finished the voter), between 1
   second and 15 minutes, minus up to half of it as jitter: the attempts are
   due about 1, 2, 4, 8… seconds after the vote, without counting them. A
   longer delay the endpoint asks for wins. Retries end when the retry
   window, counted from the vote that finished the voter, ends: the carrier
   is then `failed`.
6. **The review.** The `review_vote_notifications` task of the Windmill beat
   runs every 60 seconds (`--review-vote-notifications-interval`). It finds
   the voters with a pending vote that is due: its next attempt's time has
   come, or it was never decided on and was cast more than 60 seconds ago.
   These are the notifications to be sent again, the votes whose
   confirmation was awaited, and the votes whose task could not be sent
   after the commit, was lost with the broker, or could not read or write
   the database. It sends the task of each voter, up to 5,000 a run. A task
   the review sends is dropped if no worker takes it within 90 seconds, so a
   slow queue is not filled with repeats; a voter still due is found by a
   later review. Retries go out with the first review after they are due.

A task carries the election event, the voter's ID and their username. A
task the review sends carries no username: it is read from the identity
provider's database.

The notification task calls a system outside the platform, so it runs on the
communication queue. It is acknowledged when it ends, so a worker that stops
with it leaves it to another worker. The review runs on the beat queue.

### The state

The state of a vote's notification is in two columns of `cast_vote`:

| Column | Meaning |
|---|---|
| `notification_status` | `pending`: not decided yet, or not delivered yet. `delivered`. `failed`: refused for good by the endpoint, not delivered within the retry window, or the voter has no username. Empty: the vote carries no notification. |
| `notification_next_attempt_at` | While pending, when the vote is next due: the next attempt, the end of a claim, or the next look at a vote whose confirmation is awaited. Empty for a vote never decided on. |

A state is written only while the vote is pending with the next attempt the
writer read. The columns hold no endpoint, request or answer, and the
voters' Hasura roles cannot read them. Why a vote carries nothing is in the
log, not in the vote.

The elections the voter's session was authorized for, when it was
restricted to some, are kept with the vote at cast, in the
`vote_notification` key of its `annotations`:

```json
{"authorized_election_ids": ["…"]}
```

A vote cast before the tenant had the settings carries no notification. The
[reconciliation](#reconciliation) lists its voter.

### When a voter has cast all their ballots

A voter has cast all their ballots with the first of their valid votes, in
the order they were cast, after which they had a valid vote in every
election they could still vote in when that vote was cast. These are the
elections with a published ballot style for the area the voter voted in,
without

- the elections the voter's session was not authorized for. The elections
  in the session's `authorized-election-ids` claim are kept with the vote,
  so a voter restricted to some of the area's elections is finished once
  those have a vote;
- the elections whose published ballot style has only acclaimed contests.
  The voting portal shows such an election and casts no ballot for it;
- the elections that were not open on the vote's channel when the vote was
  cast, by the rule the voting portal applies to send a voter to the end of
  voting (`sequent_core::services::voting_availability`, which the portal
  calls through WASM). An election that closed before the vote, or had not
  opened yet, is not waited for. The vote's own election always counts: a
  vote accepted in a grace period is cast after its election closed.

The statuses at the vote's time are read from the elections' and the
election event's recorded dates, which keep only the first and the last
start, pause and stop of each channel: for a channel paused or reopened
more than once, the time between the first and the last change is
approximated. An election or election event whose status cannot be read is
taken to be open.

The notification follows the vote that finished the voter, so it can precede
the voter's visit to an election with only acclaimed contests. An election
whose ballot style has no contests, or cannot be read, is waited for.

A vote that waits for an external confirmation (still in progress) is looked
at again after the backoff until it is valid or its retry window ends. A
vote that was discarded counts for nothing. While the settings cannot be
read, the voter's pending votes wait 15 minutes; while no signing key can
be read, the attempt is retried with the backoff. If the tenant's settings
were removed, the voter's pending votes are cleared with nothing sent.

### Delivery guarantee

A committed vote is never without its pending notification, and a pending
vote is followed until it is decided on:

- When the task cannot be sent after the commit (logged as `The vote
  notification task could not be sent` or `Timed out sending the vote
  notification task`), or the broker loses it, the notification is late, not
  lost: the review sends the voter's task 1 to 2 minutes after the vote.
- A notification that is not delivered within the retry window is given up,
  and one the endpoint refuses for good is not sent again. Both are
  `failed` on their carrier and are in the reconciliation.

What is not guaranteed is that a request is sent only once. The same
notification can arrive more than once, always with the same ID, so the
receiver must accept repeats by `notification_id`:

- A worker stops after sending and before writing the outcome, or the
  outcome cannot be written: the claim runs out and the voter is decided
  on again.
- An answer is lost on its way back.

Every decision logs one line, `Vote notification attempt`, with
`election_event_id`, `cast_vote_id` (the carrier), `notification_id`,
`http_status`, `code`, `error`, `retry_in_secs` and `outcome`:

| `outcome` | Meaning |
|---|---|
| `delivered`, `failed` | As written on the carrier. `failed` with the error `The voter has no username` when the receiver cannot be told about the voter. |
| `expired` | Not delivered within the retry window: written as `failed`. |
| `retry` | To be attempted again in `retry_in_secs`. |
| `not_finished` | The voter has ballots left. Their pending votes were cleared. |
| `waiting_for_confirmation` | The voter has ballots left, and a vote of theirs awaits its confirmation. |
| `already_notified` | The voter was notified of already. Their pending votes were cleared. |
| `not_due` | The carrier is being sent, or is to be sent again later. |
| `nothing_pending` | The voter has no pending vote. |
| `no_settings` | The tenant's settings were removed. The voter's pending votes were cleared. |
| `superseded` | Another decision took the carrier after the claim ran out: the outcome was not written. |
| `unknown` | The votes could not be read or written. They are as they were, and the review decides again. |

Request bodies, the endpoint and voters are not logged. Windmill exports no
metrics for notifications.

## Keys

Each tenant has its own keys, which sign for all its election events. Keys
are `RS256`: RSA of at least 2,048 bits; 3,072 bits are recommended. The
platform does not create keys: the operator creates the key pair, hands the
public key to the receiver and imports the private key into the platform's
secrets, where it is kept under
`vote_notification_signing_key-<tenant>-<kid>`. Private keys never appear in
the settings.

### Creating a key pair

Create the private key, as PKCS#8 PEM, on a machine you trust:

```bash
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072 -out 2026-02.key.pem
chmod 600 2026-02.key.pem
```

Derive the public key, as SubjectPublicKeyInfo (SPKI) PEM, and send it to
the receiver:

```bash
openssl pkey -in 2026-02.key.pem -pubout -out 2026-02.pub.pem
```

The key's fingerprint, the `public_key_sha256` the platform reports, is the
SHA-256 of the public key's SPKI in DER, in lowercase hexadecimal. The
receiver can compare it with the one computed from the public key it got:

```bash
openssl pkey -pubin -in 2026-02.pub.pem -outform DER | openssl dgst -sha256 -r | cut -d' ' -f1
```

### Importing a key

Keys are imported with `step-cli`, by an administrator of the tenant with
the `election-event-write` permission. `import-vote-notification-key` reads
the private key from a file, in PKCS#8 PEM (`BEGIN PRIVATE KEY`) or PKCS#1
PEM (`BEGIN RSA PRIVATE KEY`), stores it for the administrator's tenant and
prints, as JSON, the fields `kid`, `alg`, `active_from` (the entry for the
`keys` setting), `public_key` (SPKI PEM) and `public_key_sha256` (the
fingerprint). The private key is never printed. A key the platform cannot
use, such as one that is not RSA or has fewer than 2,048 bits, is refused,
and an existing key ID is refused too: a key is never replaced.

```bash
cli step import-vote-notification-key \
  --kid 2026-02 --alg RS256 --active-from 2026-02-01T00:00:00Z \
  --private-key-file 2026-02.key.pem
```

A key ID has up to 64 letters, digits, `-`, `_` or `.`.

The private key passes through the GraphQL API once, as a variable of the
import, so import it over TLS. Hasura can write that request, the key
included, to its logs: its query log records the variables of every
request, and `http-log` can record the request too, also when the import is
refused. Before importing, check that `HASURA_GRAPHQL_ENABLED_LOG_TYPES`
does not include the query log and that `HASURA_GRAPHQL_DEV_MODE` is off.
The deployment templates leave the query log out, and only the development
environment enables it. After importing, search Hasura's logs for
`PRIVATE KEY`. A key found there is exposed: leave it out of the settings
and import a new one under another key ID.

Check that the printed `public_key_sha256` is the fingerprint the receiver
has, then add the printed entry (`kid`, `alg`, `active_from`) to the `keys`
of the tenant's settings (see [Settings](#settings)), and delete the
private key file:

```bash
rm 2026-02.key.pem
```

### Rotation

The newest key whose `active_from` has passed signs. To rotate, create a
new key pair, hand its public key to the receiver, import the private key
with a future `active_from` and add its entry to the settings. Once the new
key signs, remove the old key's entry from the settings.

A key entry whose key cannot be read, because it is not imported yet, its
`kid` is mistyped or its secret was removed, is left out with a warning
naming its `kid` (`Vote notification key left out`): the other keys still
sign. Notifications are retried only when no key that has become active can
be read.

## Reconciliation

```bash
cli step vote-notification-reconciliation \
  --election-event-id <election event> --output reconciliation.jws
```

The command needs the same permission as the key import, and the election
event must be one of the administrator's tenant that their permission
labels cover. The document is built while the command waits, for up to two
minutes.

The file is one compact JWS, signed like a notification with the tenant's
active key, with `iss`, `aud`,
`iat`, `reconciliation_id`, `election_event_id`, `realm`, `generated_at`,
`total_voters` and `votes`: the `notification_id`, `voter_id` and `voted_at`
of every notification the votes on record give.

The document is built from the election event's valid votes, replayed in
order: one entry per voter who cast all their ballots, of the vote that
completed them, whether or not their notification was delivered. Usernames are read from the identity provider's
database. Its IDs are the ones the notifications carried.

The document does not say which notifications were delivered. That is in
the [state](#the-state) of the voter's votes.

The elections a session was authorized for are read from the vote's
annotations. A voter whose vote does not name them is taken to have been
authorized for all the elections of their area.

## Upgrading

The migration `1796400000000_cast_vote_notification_columns` adds the
columns `notification_status` and `notification_next_attempt_at` to
`cast_vote`, and the partial index `idx_cast_vote_notification_due` on the
pending votes, which the review's scan uses. It copies the state of the
votes cast while the state was kept in their annotations (`pending`,
`delivered`; `failed` and `expired` become `failed`), and drops the index
`idx_cast_vote_notification_pending` of the previous migration. Their
pending votes are decided on by the next review.

The migration holds the table while it copies the state and builds the
index, which reads the whole table: on a deployment with many votes, run it
outside a voting period. It gives up after waiting 5 seconds for the table,
and can be run again.

## Tests

The tests need a disposable PostgreSQL database with the migrations of
`hasura/migrations/backend-db` applied and the foreign keys of the
`sequent_backend` schema dropped: their fixture inserts votes for areas that
have no row. To drop the foreign keys:

```sql
DO $$ DECLARE r record; BEGIN
  FOR r IN SELECT conrelid::regclass AS tbl, conname FROM pg_constraint
           WHERE contype = 'f' AND connamespace = 'sequent_backend'::regnamespace LOOP
    EXECUTE format('ALTER TABLE %s DROP CONSTRAINT %I', r.tbl, r.conname);
  END LOOP;
END $$;
```

```bash
export CAST_VOTE_TEST_DATABASE_URL=…

# When a voter has cast all their ballots
cargo test -p windmill --lib \
  services::vote_notifications::event_tests -- --include-ignored --test-threads=1

# Key storage, settings and delivery to a mock endpoint
cargo test -p windmill --lib \
  services::vote_notifications::notify_tests -- --include-ignored --test-threads=1

# Reconciliation
cargo test -p windmill --lib \
  services::vote_notifications::reconcile_tests -- --include-ignored --test-threads=1

# The state on the votes and the review's scan
cargo test -p windmill --lib \
  services::vote_notifications::review_tests -- --include-ignored --test-threads=1

# All of them, with the unit tests
cargo test -p windmill --lib \
  services::vote_notifications -- --include-ignored --test-threads=1
```
