---
id: vote_notifications
title: Vote notifications
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

An election event can tell a system outside the platform that a voter has
finished voting. Windmill sends a signed HTTP request when a plugin asks for
one. What is sent, to whom, and how the answer is read are the plugin's: the
contract with the receiver. Signing keys, sending and retrying are Windmill's,
and are the same for any plugin.

A typical plugin notifies once per voter, when the voter has cast every
ballot available to them. The example plugin in
`packages/plugins/vote_notification_example` does so; see
[Writing a vote notification plugin](./16-writing-a-vote-notification-plugin.md).

The browser redirect at the end of voting is best effort, because the voter
can close the tab before it happens. A notification does not depend on the
browser. It is best effort too, in a narrower way: nothing is stored for a
notification, so one can be lost or arrive twice (see
[Delivery guarantee](#delivery-guarantee)), and the
[reconciliation](#reconciliation) lists every voter whatever was delivered.

## Settings

Notifications are off unless the election event has a `vote_notification`
annotation. Its value is JSON, written as a string like any other annotation:

```json
{
  "retry_window_secs": 86400,
  "keys": [
    {"kid": "2026-01", "alg": "ES256", "active_from": "2026-01-01T00:00:00Z"}
  ],
  "plugin": "vote-notification-example",
  "config": {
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
| `plugin` | The name of the plugin that holds the contract, as its manifest gives it. |
| `config` | The plugin's own settings. Windmill passes them to the plugin as they are. |

Unknown fields are refused. The settings are in the annotations and not in
the presentation because voters can read the presentation.

## Plugins

A vote notification plugin is a plugin of the
[plugins manager](./10-tutorials/04-plugins-manager-guide.md) that declares
the four vote notification hooks. Windmill calls the hooks of the one plugin
the settings name, never of every plugin that declares them.

Plugins are loaded when a process starts, from the `plugins/` prefix of the
public bucket and of the private bucket. A plugin with a contract that must
not be downloadable goes in the private bucket. Only files with a `.wasm`
name are loaded. Plugin names are unique: the public bucket is read first,
and a second file that registers a name already taken is not loaded and is
reported in the log. Every Windmill worker that runs the notification task,
and the `vote_notifications` command, loads them; a new or changed plugin
file needs those processes restarted. While the plugin of an election event
is not loaded, its notifications are retried every 5 minutes until their
retry window ends.

A plugin never sees a private key. It asks the host to sign, and the host
signs with the active key of the election event the hook was called for.

## The example plugin's contract

Each notification is a `POST` to the endpoint with `Content-Type:
application/jose`. The body is a compact JWS signed with `RS256` or `ES256`,
with the key's `kid` in its header and these claims:

| Claim | Value |
|---|---|
| `iss`, `aud` | From the settings. |
| `iat`, `exp` | When the request was signed, and 300 seconds later. |
| `jti`, `notification_id` | The notification's ID. It is made of the election event, the plugin's name and the key, so it is the same on every attempt, on a repeat and in the reconciliation. |
| `election_event_id` | The election event. |
| `realm` | The election event's Keycloak realm. |
| `voter_id` | The voter's username. |
| `voted_at` | When the vote that completed the voter was cast, in UTC. |

The request never carries the area, the ballot, its content or its tracker.

| Answer | Effect |
|---|---|
| `2xx` | Delivered. Final. |
| `429`, `5xx`, `401` | Sent again: after the `Retry-After` of a `429` (seconds or an HTTP date), otherwise after a backoff that doubles from 1 second up to 5 minutes, with jitter. |
| Any other `4xx` | Failed. Final, not sent again. |

A JSON answer can carry a `code`, which is logged with the attempt. A
network error or a timeout (10 seconds) is retried with the backoff. A delay
the receiver asks for is kept between 1 second and 5 minutes. The request is
signed again for every attempt.

The receiver must accept repeats, by `notification_id`: the same notification
can arrive more than once.

## How it works

1. **The vote.** When the election event has the annotation, an accepted
   vote sends the `notify_vote_cast` task once its transaction is committed.
   A refused vote sends none. The vote stands whatever happens to the task.
2. **The task.** It builds the voter event from the committed votes: the
   event's `event_id` is the vote's ID and its `cast_at` the vote's time. It
   asks the plugin for the event's key. With no key there is no notification.
   If the voter's previous vote already gave the same key, that vote sent
   the notification and this one is a duplicate: a voter who votes again
   after finishing is not notified of again.
3. **The request.** The task asks the plugin for the request, signs it, sends
   it outside any transaction and gives the answer to the plugin to read.
4. **Retries.** An attempt that must be repeated ends the task with a retry
   of its own delay: 1 second doubling up to 5 minutes, with jitter, or the
   delay the endpoint asks for, capped the same. Retries end when the retry
   window, counted from the vote, ends.

Nothing is stored for a notification: there are no tables, and the task in
the broker is its only state. The task calls a system outside the platform,
so it runs on the communication queue. It is acknowledged when it ends, so a
worker that stops with it leaves it to another worker.

### When a voter has cast all their ballots

The task counts the elections the voting portal gives the voter a ballot
for: those with a published ballot style for the area the voter voted in,
without

- the elections the voter's session was not authorized for. The elections
  in the session's `authorized-election-ids` claim travel with the vote's
  task, so a voter restricted to some of the area's elections is finished
  once those have a vote;
- the elections whose published ballot style has only acclaimed contests.
  The voting portal shows such an election and casts no ballot for it.

The voter has cast all their ballots when each of the remaining elections
has a valid vote of theirs. The notification follows the last of those
votes, so it can precede the voter's visit to an election with only
acclaimed contests. An election whose ballot style has no contests, or
cannot be read, is waited for.

A vote that waits for an external confirmation (still in progress) has its
task retried until the vote is valid; a vote that was discarded gives no
notification. While the settings or a signing key cannot be read, or the
plugin is not loaded, the task is retried every 5 minutes. If the annotation
was removed, the task ends with nothing sent.

### Delivery guarantee

Delivery is best effort:

- A notification is lost when its task cannot be sent after the commit
  (logged as `The vote notification task could not be sent` or `Timed out
  sending the vote notification task`), or when the broker loses the task.
- A notification that is not delivered within the retry window is given up
  (`expired`), and one the endpoint refuses for good is not sent again
  (`failed`).
- The same notification can arrive more than once, with the same ID: when a
  worker stops after sending and another repeats the task, when an answer is
  lost, or when two votes of a voter are committed at the same moment.
- There is no record of what was delivered other than the log.

The [reconciliation](#reconciliation) is what closes the gap: it is built
from the votes, not from what was sent.

Every attempt logs one line, `Vote notification attempt`, with
`cast_vote_id`, `election_event_id`, `notification_id`, `contract`,
`attempt`, `http_status`, `code`, `error`, `retry_in_secs` and `outcome`:
`delivered`, `failed`, `expired`, `retry`, or why nothing was sent
(`no_notification`, `duplicate`, `refused`, `no_settings`, `no_vote`,
`vote_not_valid`). Request bodies, the endpoint and voters are not logged.
Windmill exports no metrics for notifications.

## Keys

Private keys are PKCS#8 in PEM, `RS256` (RSA, 3,072 bits) or `ES256` (P-256).
They are kept in the platform's secrets, under
`vote_notification_signing_key-<tenant>-<election event>-<kid>`, and never
appear in the settings.

The `vote_notifications` command of Windmill manages them. It runs with
Windmill's environment (its database and `SECRETS_BACKEND` settings).
`generate-key` creates a key, stores its private part and prints its entry
for the `keys` setting with its public key (SPKI PEM and SHA-256
fingerprint). The private key is never printed, and an existing key is never
replaced:

```bash
vote_notifications --tenant-id <tenant> --election-event-id <election event> \
  generate-key --kid 2026-02 --alg ES256 --active-from 2026-02-01T00:00:00Z
```

The newest key whose `active_from` has passed signs. To rotate, generate the
new key with a future `active_from`, add it to the settings, hand its public
key to the receiver, and remove the old key from the settings once it no
longer signs. Print the public key of every key in the settings with:

```bash
vote_notifications --tenant-id <tenant> --election-event-id <election event> keys
```

## Reconciliation

```bash
vote_notifications --tenant-id <tenant> --election-event-id <election event> \
  reconcile --output reconciliation.jws
```

The file is what the plugin's reconciliation hook answers. With the example
plugin it is one compact JWS, signed like a notification, with `iss`, `aud`,
`iat`, `reconciliation_id`, `election_event_id`, `realm`, `generated_at`,
`total_voters` and `votes`: the `notification_id`, `voter_id` and `voted_at`
of every notification the votes on record give.

The document is built from the election event's valid votes, replayed in
order: one entry per key, of the first vote that gave it, whether or not its
notification was delivered. Usernames are read from the identity provider's
database. Its IDs are the ones the notifications carried.

The elections a session was authorized for are not on record, so here every
voter is taken to have a ballot in all the elections of their area: a voter
authorized for only some of them is listed once they have voted in all of
the area's.

## Tests

The tests need a disposable PostgreSQL database with the migrations of
`hasura/migrations/backend-db` applied and the foreign keys of the
`sequent_backend` schema dropped: their fixture inserts an election without
its tenant. They also need the example plugin built (see
[Writing a vote notification plugin](./16-writing-a-vote-notification-plugin.md)).
To drop the foreign keys:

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
export VOTE_NOTIFICATIONS_TEST_PLUGIN_WASM=…/wasm32-wasip2/release/vote_notification_example.wasm

# The vote's event and its task
cargo test -p windmill --lib \
  services::vote_notifications::event_tests -- --include-ignored --test-threads=1

# Keys, delivery to a mock endpoint and reconciliation
cargo test -p windmill --lib \
  services::vote_notifications::tests -- --include-ignored --test-threads=1
```
