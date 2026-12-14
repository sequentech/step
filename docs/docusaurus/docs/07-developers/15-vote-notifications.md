---
id: vote_notifications
title: Vote notifications
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

An election event can tell a system outside the platform that a voter has
finished voting. Windmill sends a signed HTTP request, once per voter, when
the voter has cast every ballot available to them. The receiver's endpoint
and the names it expects in the token are settings of the election event.

The browser redirect at the end of voting is best effort, because the voter
can close the tab before it happens. A notification does not depend on the
browser: every vote of the election event is stored with a marker for its
notification, and the marker is followed until the notification is delivered,
refused or given up (see [Delivery guarantee](#delivery-guarantee)). The
[reconciliation](#reconciliation) lists every voter with what became of their
notification.

## Settings

Notifications are off unless the election event has a `vote_notification`
annotation. Its value is JSON, written as a string like any other annotation:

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

Unknown fields are refused. The settings are in the annotations and not in
the presentation because voters can read the presentation.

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
| `jti`, `notification_id` | The notification's ID. It is made of the election event and the voter, so it is the same on every attempt, on a repeat and in the reconciliation. |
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

1. **The vote.** When the election event has the annotation, a vote is
   stored with a pending [marker](#the-marker) in its own annotations, in
   the same `INSERT` as the vote. Once the transaction is committed the
   `notify_vote_cast` task is sent. A refused vote stores nothing and sends
   nothing. The vote stands whatever happens to the task.
2. **The task.** It reads the vote and its marker, and goes on only when the
   marker is pending and counts the attempts the task was sent with. It
   reads the voter's committed votes. Unless the voter has
   cast all their ballots there is no notification. The vote that notifies
   is the one that finished the voter: the first, in the order they were
   cast, that left a vote in every election. Any other vote of the voter is
   a duplicate, so a voter who votes again after finishing is not notified
   of again, and votes whose tasks run late or out of order give one
   notification. An earlier vote notifies in place of the finishing one
   only when that one was already settled as `not_due`.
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
   review. A review sends at most 20 batches of `DEFAULT_SQL_BATCH_SIZE`
   votes (1,000 by default).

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
| `reason` | For `not_due`, why: `no_notification` (the voter has ballots left), `duplicate` (another vote of the voter is the one that notifies), `refused` (the voter has no username to send), `no_settings` (the annotation was removed) or `vote_not_valid` (the vote was discarded). |
| `authorized_election_ids` | The elections the voter's session was authorized for, when the session was restricted to some. |

A marker is written only while it is pending and counts the attempts the
writer read, so of two tasks of the same vote only the first to write goes
on. The marker holds no endpoint, request or answer.

Whoever can read a vote's `annotations` can read its marker. That includes
the voter, for their own votes, as with the IP address and the country
already kept there.

A vote cast before the election event had the annotation has no marker and
gives no notification. The [reconciliation](#reconciliation) lists it.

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
is retried every 5 minutes. If the annotation
was removed, the marker is settled as `not_due` with nothing sent.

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
`cast_vote_id`, `election_event_id`, `notification_id`, `attempt`,
`http_status`, `code`, `error`, `retry_in_secs` and `outcome`:

| `outcome` | Meaning |
|---|---|
| `delivered`, `failed`, `expired` | Settled, as the marker says. |
| `retry` | To be attempted again in `retry_in_secs`. |
| `no_notification`, `duplicate`, `refused`, `no_settings`, `vote_not_valid` | Settled as `not_due` with this reason. |
| `settled` | The marker was already settled. Nothing was sent. |
| `superseded` | The marker counts other attempts than the task's, or another task wrote it first: the task is a repeat and stops. |
| `no_marker` | The vote has no marker. Nothing was sent. |
| `no_vote` | The vote does not exist. |
| `unknown` | The vote or its marker could not be read, or the outcome could not be written. The marker is as it was and the review sends the vote again. |

Request bodies, the endpoint and voters are not logged. Windmill exports no
metrics for notifications.

## Keys

Private keys are PKCS#8 in PEM, `RS256` (RSA, 3,072 bits).
They are kept in the platform's secrets, under
`vote_notification_signing_key-<tenant>-<election event>-<kid>`, and never
appear in the settings.

Keys are managed with `step-cli`, by an administrator with the
`election-event-write` permission. `generate-vote-notification-key` creates
a key, stores its private part and prints it as JSON, with the fields
`kid`, `alg`, `active_from` (the entry for the `keys` setting),
`public_key` (SPKI PEM) and `public_key_sha256` (the fingerprint). The
private key is never printed, and an existing key is never replaced:

```bash
cli step generate-vote-notification-key \
  --election-event-id <election event> \
  --kid 2026-02 --alg RS256 --active-from 2026-02-01T00:00:00Z
```

A key ID has up to 64 letters, digits, `-`, `_` or `.`.

The newest key whose `active_from` has passed signs. To rotate, generate the
new key with a future `active_from`, add it to the settings, hand its public
key to the receiver, and remove the old key from the settings once it no
longer signs. Print the public key of every key in the settings, as a JSON
object whose `keys` list has the same fields, with:

```bash
cli step vote-notification-keys --election-event-id <election event>
```

## Reconciliation

```bash
cli step vote-notification-reconciliation \
  --election-event-id <election event> --output reconciliation.jws
```

The command needs the same permission as the keys. The document is built
while the command waits, for up to two minutes.

The file is one compact JWS, signed like a notification, with `iss`, `aud`,
`iat`, `reconciliation_id`, `election_event_id`, `realm`, `generated_at`,
`total_voters` and `votes`: the `notification_id`, `voter_id` and `voted_at`
of every notification the votes on record give.

The document is built from the election event's valid votes, replayed in
order: one entry per voter who cast all their ballots, of the vote that
completed them, whether or not their notification was delivered. Usernames are read from the identity provider's
database. Its IDs are the ones the notifications carried.

The document does not say which notifications were delivered. That is in
the [marker](#the-marker) of each entry's vote.

The elections a session was authorized for are read from the vote's marker.
A voter whose vote has no marker is taken to have a ballot in all the
elections of their area.

## Upgrading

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
`sequent_backend` schema dropped: their fixture inserts an election without
its tenant. To drop the foreign keys:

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

# Keys, delivery to a mock endpoint, the marker, the review's scan and
# reconciliation
cargo test -p windmill --lib \
  services::vote_notifications::tests -- --include-ignored --test-threads=1
```
