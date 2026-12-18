---
id: vote_notifications
title: Vote notifications
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

A tenant can tell a system outside the platform that a voter has voted.
Windmill sends a signed HTTP request when the voter has cast every ballot
available to them in an election event or, if the election event says so,
when they cast a ballot in each election. The receiver's endpoint and the
names it expects in the token are settings of the tenant, and apply to
every election event of the tenant. The tenant turns notifications on with
a policy, and each election event says with policies of its own what its
votes are notified of.

The browser redirect at the end of voting is best effort, because the voter
can close the tab before it happens. A notification does not depend on the
browser: every vote cast while notifications are on is stored with a
marker for its notification, and the marker is followed until the
notification is delivered, refused or given up (see [Delivery guarantee](#delivery-guarantee)). The
[reconciliation](#reconciliation) lists every voter with what became of their
notification.

## Settings

The settings are the `vote_notification` key of the tenant's `settings`
(`sequent_backend.tenant.settings`). Its value is a JSON object, or the same
JSON written as a string:

```json
{
  "policy": "enabled",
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
| `policy` | `enabled` or `disabled`. Default `disabled`. See [Turning notifications on and off](#turning-notifications-on-and-off). |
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

An administrator with the `vote-notification-write` permission edits the
settings in the admin portal, under **Settings** > **Integrations** (see the
[administrator's guide](../02-election_managers/02-reference/user-manual/settings/settings_integrations.md#vote-notifications)).
The portal saves them with the `save_vote_notification_settings` action,
which refuses settings a notification could not be sent with: an unknown
field, a missing endpoint, a certificate that cannot be read or a key that
is not in the tenant's secrets. The action replaces the
`vote_notification` entry and leaves the tenant's other settings as they
are. Import the keys first (see [Keys](#keys)).

### Turning notifications on and off

Two policies decide whether a vote is notified of, and both are `disabled`
unless set:

| Policy | Where | Edited in |
|---|---|---|
| The tenant's | `policy` in the settings above: `enabled` or `disabled` | **Settings** > **Integrations** |
| The election event's | `vote_notification_policy` in the election event's presentation | The election event's **Data** tab |

The election event's policy also says what is notified of:

| `vote_notification_policy` | Notifications |
|---|---|
| `disabled` | None. The default. |
| `all-ballots-cast` | One per voter, when the voter [has cast all their ballots](#when-a-voter-has-cast-all-their-ballots) in the election event. |
| `each-election` | One per voter and election, when the voter casts a ballot in the election. It carries the `election_id`. |

A vote is notified of only when the tenant's policy is `enabled` and its
election event's is not `disabled`. Configuring a receiver therefore makes
no election event notify on its own, and a new election event does not
notify until its policy is set. While the tenant's policy is `disabled` no
election event of the tenant notifies, and the rest of the settings, keys
included, are kept.

A second policy of the election event,
`vote_notification_revote_policy`, says what a voter's later votes give:

| `vote_notification_revote_policy` | Later votes |
|---|---|
| `first-vote` | Nothing: a voter who votes again is not notified of again. The default. |
| `every-vote` | Each valid vote the voter casts after the one that was notified of sends a notification of its own, with its own `notification_id` and the time of that vote. With `all-ballots-cast` these are the votes cast after the voter finished; with `each-election`, the later votes in the same election. |

Votes read the tenant's policy and the election event's
`vote_notification_policy` when they are cast, so turning notifications on
applies to the next vote. A vote cast while they were off has no marker
and is never notified of. A vote cast while they were on whose
notification is still pending when either is turned off is settled at its
next attempt as `not_due`, with the reason `disabled`: it is not sent, and
turning notifications on again does not send it. What a pending vote gives
is read at each attempt, so a change between `all-ballots-cast` and
`each-election`, or of the revote policy, applies to the votes still
pending too. Change them before voting starts: the receiver would
otherwise get notifications of both kinds for the same election event.

The election event's policies are in its presentation, like the event's
other policies, so they are exported and imported with the election event
and voters can read them. They hold nothing about the receiver.

The Windmill beat must run: it schedules the review that sends again the
votes whose task was lost (see [How it works](#how-it-works)).

## The request

Each notification is a `POST` to the endpoint with `Content-Type:
application/jose`. The body is a compact JWS signed with `RS256`,
with the key's `kid` in its header and these claims:

| Claim | Value |
|---|---|
| `iss`, `aud` | From the settings. |
| `iat`, `exp` | When the request was signed, and 300 seconds later. |
| `jti`, `notification_id` | The notification's ID. It is made of the election event and the voter, of the election too with `each-election`, and of the vote for a later vote notified of under `every-vote`. It is therefore the same on every attempt, on a repeat and in the reconciliation. |
| `election_id` | The election the vote was cast in. Only with `each-election`. |
| `election_event_id` | The election event. |
| `realm` | The election event's Keycloak realm. |
| `voter_id` | The voter's username. |
| `voted_at` | When the vote that completed the voter was cast, in UTC. |

The request never carries the area, the ballot, its content or its tracker.

| Answer | Effect |
|---|---|
| `2xx` | Delivered. Final. |
| `429`, `5xx` | Sent again: after the `Retry-After` of a `429` given as a number of seconds (an HTTP date is ignored), otherwise after a backoff that doubles from 1 second up to 5 minutes, with jitter. |
| `401` | Sent again after the backoff, since the next attempt is signed again. With `webhook.retryable_unauthorized_codes`, only when the answer's `code` is in the list; a `401` with another code, or with none, is then final, and an empty list makes every `401` final. |
| Any other `4xx` | Failed. Final, not sent again. |

A JSON answer can carry a `code`, which is logged with the attempt. A
network error or a timeout (10 seconds) is retried with the backoff.
Redirects are not followed. A delay
the receiver asks for is kept between 1 second and 5 minutes. The request is
signed again for every attempt.

The receiver must accept repeats, by `notification_id`: the same notification
can arrive more than once.

## How it works

1. **The vote.** When the [policies](#turning-notifications-on-and-off) of
   the vote's tenant and election event turn notifications on, a vote is stored with a pending [marker](#the-marker) in its own annotations, in
   the same `INSERT` as the vote. Once the transaction is committed the
   `notify_vote_cast` task is sent. A refused vote stores nothing and sends
   nothing. The vote stands whatever happens to the task.
2. **The task.** It reads the vote and its marker, and goes on only when the
   marker is pending and counts the attempts the task was sent with. It
   reads the voter's committed votes. With `all-ballots-cast`, unless the
   voter has cast all their ballots there is no notification. The vote
   that notifies is the one that finished the voter: the first, in the
   order they were cast, that left a vote in every election. Any other
   vote of the voter is a duplicate, so a voter who votes again after
   finishing is not notified of again, and votes whose tasks run late or
   out of order give one notification. An earlier vote notifies in place
   of the finishing one only when that one was already settled as
   `not_due`. With `each-election` the vote that notifies is the voter's
   first valid vote in its election, and their other votes in that
   election are duplicates. With the revote policy `every-vote`, the votes
   cast after the one that notifies are not duplicates: each sends a
   notification of its own.
3. **The request.** The task builds the request, signs it, sends it outside
   any transaction and reads the answer.
4. **The outcome.** The task writes it in the marker: `delivered`, `failed`,
   `expired`, or `not_due` with the reason when the vote gives no
   notification.
5. **Retries.** An attempt that must be repeated leaves the marker pending
   with one more attempt and the time of the next, and sends a new task for
   that time. The delay is 1 second doubling up to 5 minutes, with jitter,
   or the delay the endpoint asks for, capped the same. Retries end when the
   retry window, counted from the vote, ends.
6. **The review.** The `review_vote_notifications` task of the Windmill beat
   runs every 60 seconds (`--review-vote-notifications-interval`). It takes
   the votes whose marker is pending and more than 3 minutes overdue,
   counted from the time of the next attempt or, for a vote never attempted,
   from its casting, and sends their task again. These are the votes whose
   task could not be sent after the commit, was lost with the broker, or
   could not read or write the database. A task the review sends is dropped
   if no worker takes it within 3 minutes, so a slow queue is not filled
   with repeats; the vote is then overdue again and is taken by a later
   review. A review sends at most 20 batches of 1,000 votes, so at most
   20,000 votes a minute.

No table is added. The marker is the notification's state, and a task only
carries the vote's ID, the voter's username and the attempts the marker
counted when the task was sent. A task the review sends carries no username:
it is read from the identity provider's database.

The notification task calls a system outside the platform, so it runs on the
communication queue. It is acknowledged when it ends, so a worker that stops
with it leaves it to another worker. The review runs on the beat queue.

### The marker

The marker is the `vote_notification` key of the vote's `annotations`:

```json
{
  "status": "pending",
  "attempts": 2,
  "next_attempt_at": "2026-01-02T03:04:09.120Z",
  "updated_at": "2026-01-02T03:04:07.120Z",
  "authorized_election_ids": ["…"]
}
```

| Field | Meaning |
|---|---|
| `status` | `pending`: not settled yet, or not delivered yet. `delivered`. `failed`: refused for good by the endpoint. `expired`: not delivered within the retry window. `not_due`: the vote gives no notification. |
| `attempts` | The attempts made so far. A vote that was just cast has 0. |
| `next_attempt_at` | While pending, when the next attempt is due. |
| `updated_at` | When the marker was last written by an attempt. For a delivered notification, when it was delivered. |
| `reason` | For `not_due`, why: `no_notification` (the voter has ballots left), `duplicate` (another vote of the voter is the one that notifies), `refused` (the voter has no username to send), `no_settings` (the tenant's settings were removed) or `vote_not_valid` (the vote was discarded). |
| `authorized_election_ids` | The elections the voter's session was authorized for, when the session was restricted to some. |

A marker is written only while it is pending and counts the attempts the
writer read, so of two tasks of the same vote only the first to write goes
on. The marker holds no endpoint, request or answer.

Whoever can read a vote's `annotations` can read its marker. That includes
the voter, for their own votes, as with the IP address and the country
already kept there.

A vote cast before the tenant had the settings has no marker and gives no
notification. The [reconciliation](#reconciliation) lists it.

### When a voter has cast all their ballots

The task counts the elections the voting portal gives the voter a ballot
for: those with a published ballot style for the area the voter voted in,
without

- the elections the voter's session was not authorized for. The elections
  in the session's `authorized-election-ids` claim are kept in the vote's
  marker, so a voter restricted to some of the area's elections is finished
  once those have a vote;
- the elections whose published ballot style has only acclaimed contests.
  The voting portal shows such an election and casts no ballot for it.

The voter has cast all their ballots when each of the remaining elections
has a valid vote of theirs. The notification follows the last of those
votes, so it can precede the voter's visit to an election with only
acclaimed contests. An election whose ballot style has no contests, or
cannot be read, is waited for.

A vote that waits for an external confirmation (still in progress) is
retried until the vote is valid; a vote that was discarded gives no
notification. While the settings or a signing key cannot be read, the vote
is retried every 5 minutes. If the tenant's settings were removed, the
marker is settled as `not_due` with nothing sent.

### Delivery guarantee

A committed vote is never without its marker, and a pending marker is
followed until it is settled:

- When the task cannot be sent after the commit (logged as `The vote
  notification task could not be sent` or `Timed out sending the vote
  notification task`), or the broker loses it, the notification is late, not
  lost: the review sends the vote again, 3 to 4 minutes after it was due.
- A notification that is not delivered within the retry window is given up
  (`expired`), and one the endpoint refuses for good is not sent again
  (`failed`). Both stay in the marker and in the reconciliation.

What is not guaranteed is that a request is sent only once. The same
notification can arrive more than once, always with the same ID, so the
receiver must accept repeats by `notification_id`:

- A worker stops after sending and before writing the marker, or the marker
  cannot be written: the vote is attempted again.
- An answer is lost on its way back.
- The review sends a vote again while its earlier task is still waiting in
  a queue, and both are attempted at the same moment.
- Two votes of a voter are committed at the same moment.
- A task of an earlier vote runs late, after the voter's later vote
  finished them. It reads the votes as they are then, finds all ballots
  cast and sends the notification too, with the earlier vote's time as
  `voted_at`.

Every attempt logs one line, `Vote notification attempt`, with
`cast_vote_id`, `election_event_id`, `notification_id`, `policy` (the
election event's `vote_notification_policy`), `election_id` (when the
notification names an election), `attempt`, `http_status`, `code`,
`error`, `retry_in_secs` and `outcome`:

| `outcome` | Meaning |
|---|---|
| `delivered`, `failed`, `expired` | Settled, as the marker says. |
| `retry` | To be attempted again in `retry_in_secs`. |
| `no_notification`, `duplicate`, `disabled`, `refused`, `no_settings`, `vote_not_valid` | Settled as `not_due` with this reason. |
| `settled` | The marker was already settled. Nothing was sent. |
| `superseded` | The marker counts other attempts than the task's, or another task wrote it first: the task is a repeat and stops. |
| `no_marker` | The vote has no marker. Nothing was sent. |
| `no_vote` | The vote does not exist. |
| `unknown` | The vote or its marker could not be read, or the outcome could not be written. The marker is as it was and the review sends the vote again. |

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

Keys are imported in the admin portal, under **Settings** >
**Integrations**, or with `step-cli`, by an administrator of the tenant
with the `vote-notification-write` permission. Both use the
`import_vote_notification_key` action. `import-vote-notification-key` reads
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

## Reconciliation

```bash
cli step vote-notification-reconciliation \
  --election-event-id <election event> --output reconciliation.jws
```

The admin portal downloads the same document under **Settings** >
**Integrations**. Both need the same permission as the key import, and the
election event must be one of the administrator's tenant that their
permission labels cover. The document is built while the command waits, for up to two
minutes.

The file is one compact JWS, signed like a notification with the tenant's
active key, with `iss`, `aud`,
`iat`, `reconciliation_id`, `election_event_id`, `realm`, `generated_at`,
`total_voters` and `votes`: the `notification_id`, `voter_id` and `voted_at`
of every notification the votes on record give, with the `election_id`
when the election event notifies of each election. `total_voters` counts
the voters in `votes`, each once.

The document is built from the election event's valid votes, replayed in
order under the election event's policies as they are when it is built:
with `all-ballots-cast`, one entry per voter who cast all their ballots,
of the vote that completed them; with `each-election`, one per voter and
election, of their first vote in it; with `every-vote`, one more per later
vote. An entry is listed whether or not its notification was delivered. Usernames are read from the identity provider's
database. Its IDs are the ones the notifications carried.

The document does not say which notifications were delivered. That is in
the [marker](#the-marker) of each entry's vote.

The elections a session was authorized for are read from the vote's marker.
A voter whose vote has no marker is taken to have a ballot in all the
elections of their area.

## Status

The `vote_notification_status` action, which the admin portal shows under
**Settings** > **Integrations**, counts the votes of an election event by
the status of their [marker](#the-marker): `pending`, `delivered`, `failed`,
`expired` and `not_due`, with the time the oldest pending vote was cast. It
needs the `vote-notification-write` permission.

Saving the settings from the admin portal logs `Vote notification settings
saved` in Harvest, with the tenant, the policy, the retry window and the
number of keys, and never the settings themselves.

## Upgrading

A tenant configured before the policies existed has settings without a
`policy`, and its election events have no `vote_notification_policy`, so
after the upgrade none of its votes is notified of. Enable the tenant's
policy under **Settings** > **Integrations** and, in the **Data** tab of
each election event that must notify, set its policy to
`all-ballots-cast`, which is what every election event did before. Grant the
`vote-notification-write` permission to the roles that configure
notifications: it replaces `election-event-write` for the key import and
the reconciliation.

One migration, `1795400000000_cast_vote_notification_pending_index`, adds the
partial index `idx_cast_vote_notification_pending` on `cast_vote`. It holds
only the votes with a pending marker and is what the review's scan uses. No
table and no column is added.

Building the index reads the whole table and keeps votes waiting meanwhile.
On a deployment with many votes, build it first, outside the migration,
which then finds it and does nothing:

```sql
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_cast_vote_notification_pending
ON sequent_backend.cast_vote (created_at)
WHERE annotations->'vote_notification'->>'status' = 'pending';
```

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

# The vote's event and its task
cargo test -p windmill --lib \
  services::vote_notifications::event_tests -- --include-ignored --test-threads=1

# Key storage, settings and delivery to a mock endpoint
cargo test -p windmill --lib \
  services::vote_notifications::notify_tests -- --include-ignored --test-threads=1

# Reconciliation
cargo test -p windmill --lib \
  services::vote_notifications::reconcile_tests -- --include-ignored --test-threads=1

# The marker and the review's scan
cargo test -p windmill --lib \
  services::vote_notifications::review_tests -- --include-ignored --test-threads=1

# All of them, with the unit tests
cargo test -p windmill --lib \
  services::vote_notifications -- --include-ignored --test-threads=1
```
