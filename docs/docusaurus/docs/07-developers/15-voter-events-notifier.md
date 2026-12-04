---
id: voter_events_notifier
title: Voter events and the notifier
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

An election event can tell systems outside the platform that a voter has
voted. Three parts take part, and only the last one knows the receiving
system:

1. **Voter events.** Windmill publishes an event to a RabbitMQ queue for every
   accepted vote.
2. **The notifier**, a service that consumes that queue, stores the
   notifications to deliver, sends them over HTTP and retries.
3. **Notifier plugins**, WebAssembly components that decide whether an event
   produces a notification, build the request and read the response.

The browser redirect at the end of voting is best effort, because the voter
can close the tab before it happens. A notification does not depend on the
browser.

## Voter events

Voter events are off by default. Set `voter_events_policy` in the election
event's presentation to turn them on:

| `voter_events_policy` | Effect |
|---|---|
| `disabled` (default) | Votes publish nothing. |
| `publish` | Every accepted vote publishes a `vote_cast` event. |

The vote's transaction stores a row in `sequent_backend.voter_event_outbox`,
so an accepted vote always has its event and a refused vote has none. The
`relay_voter_event_outbox` beat task (every 2 seconds, `--voter-events-interval`)
publishes each row to the durable queue `<ENV_SLUG>_voter_event_queue` with
publisher confirms and then deletes it. No worker consumes this queue. If
nothing else does either, its messages accumulate.

The message is persistent JSON. Its `message_id` and `correlation_id` are the
`event_id`:

```json
{
  "event_id": "5b0c5f0e-3d0c-4d5e-9d5c-0d8a3c1f2b6a",
  "type": "vote_cast",
  "tenant_id": "…",
  "election_event_id": "…",
  "election_id": "…",
  "voter_id": "the voter's user ID",
  "username": "the voter's username",
  "cast_at": "2026-01-02T03:04:05.678Z",
  "all_ballots_cast": true
}
```

`all_ballots_cast` is true when the voter has a valid vote in every election
that has a published ballot style for the area they voted in. These are the
elections the voting portal lists for the voter. The event never carries the
area, the ballot, its content or its tracker.

The body is built when the event is published, from committed data:

- An event is published for the vote that stored it, with that vote's time,
  once the vote is valid. Another vote of the voter, such as the one a revote
  replaces, never stands in for it.
- A vote that is still in progress keeps its event waiting. The event is
  dropped if the vote is discarded, or if it is still in progress after 24
  hours. Waiting events do not delay the events of valid votes.
- Two votes of one voter that are committed at the same moment can both say
  `all_ballots_cast`, and so does a revote. Consumers must tolerate
  duplicates, by `event_id` or by a key of their own.

## The notifier

`packages/notifier` consumes the queue with manual acknowledgements. For each
event it asks every plugin bound to the election event for a notification
key. A key means "notify", and the notifier stores a row in
`sequent_backend.notification_outbox`, unique on plugin, election event and
key. The message is acknowledged after its notifications are stored, so
stopping the notifier loses nothing, and a message delivered twice creates no
second notification.

Delivery claims the notifications that are due for a 120-second lease, sends
each outside any transaction and records the result. A notification whose
attempt never reported back is sent again when its lease ends, so delivery is
at least once. For each attempt the plugin builds the request again, with the
same notification ID.

| The plugin's reading of the response | Effect |
|---|---|
| delivered | Final. The code the plugin returns is stored. |
| retry | Sent again after the delay the plugin gives, or after a backoff that doubles from 1 second up to 15 minutes, with jitter. |
| failed | Final. Not sent again. |

A network error, a timeout or a plugin error is retried with the backoff. A
delay the plugin gives is kept between 1 second and 15 minutes. A
notification that is not delivered within its binding's retry window (24
hours by default, counted from when it was stored) becomes `expired`; so does
one whose last attempt never reported back, once the window has ended. A
retry window can be at most 10 years. Rows are never deleted: they are the
record a reconciliation is built from.

When a plugin refuses a voter event, no notification is stored for it and the
event is not asked about again. When a plugin call on an event does not
finish, for example because it was interrupted on a busy host, the plugin is
asked again, up to five times, before the event is given up for that plugin.

### Configuration

| Variable | Meaning |
|---|---|
| `NOTIFIER_CONFIG` | Path of the bindings file (below). |
| `NOTIFIER_PLUGINS_DIR` | Directory with the plugins' `.wasm` components. |
| `NOTIFIER_DATABASE_URL` | The Step database. |
| `NOTIFIER_AMQP_URL` | RabbitMQ. |
| `NOTIFIER_QUEUE` | `<ENV_SLUG>_voter_event_queue`. |
| `NOTIFIER_METRICS_ADDR` | Where the metrics are served. Default `0.0.0.0:9090`. |
| `NOTIFIER_PREFETCH`, `NOTIFIER_CONCURRENCY` | Unacknowledged messages and requests in flight. Defaults 20 and 16. |

The bindings file enables plugins for election events:

```json
{
  "bindings": [
    {
      "plugin": "notifier-example",
      "election_event_ids": ["5b0c5f0e-3d0c-4d5e-9d5c-0d8a3c1f2b6a"],
      "retry_window_secs": 86400,
      "config": {"url": "https://example.org/notifications", "issuer": "voting"},
      "keys": [
        {
          "kid": "2026-01",
          "alg": "ES256",
          "active_from": "2026-01-01T00:00:00Z",
          "private_key_file": "/keys/2026-01.pem"
        }
      ]
    }
  ]
}
```

`config` is passed to the plugin as it is. A plugin can be bound to an
election event once. The notifier refuses to start if a binding names a plugin
that is not in the plugins directory.

Plugins are loaded from a local directory, not from the public bucket that
Windmill's plugin manager reads, so a deployment can keep its plugins private.

### Keys

Private keys are PKCS#8 in PEM, `RS256` (RSA) or `ES256` (P-256). They stay in
the notifier. A plugin asks the notifier to sign and never sees a key.

The newest key whose `active_from` has passed signs. To rotate, add the new
key with a future `active_from`, hand its public key to the receiving side,
and remove the old key once it no longer signs. Print every public key with
its `kid` and SHA-256 fingerprint:

```bash
notifier --config bindings.json keys
```

A key has exactly one source:

| Field | The private key is |
|---|---|
| `private_key_file` | A file, for example one mounted from a Kubernetes secret. |
| `private_key_secret` | A secret of the platform: a row of `sequent_backend.secret`, encrypted with the master secret. |

For keys in the platform's secrets the notifier needs the same secrets backend
settings as Windmill and Harvest (`SECRETS_BACKEND` and its variables, such as
`MASTER_SECRET`, `AWS_SM_KEY_PREFIX` or `VAULT_SERVER_URL`), and `keys` needs
`NOTIFIER_DATABASE_URL`.

`generate-key` creates a key, stores it in the platform's secrets and prints
its entry for the bindings file with its public key. The private key is never
printed or written to disk, and an existing key is never replaced:

```bash
notifier --config bindings.json generate-key \
  --tenant-id 90505c8a-23a9-4cdf-a26b-4e19f6a097d5 \
  --election-event-id 5b0c5f0e-3d0c-4d5e-9d5c-0d8a3c1f2b6a \
  --plugin notifier-example --kid 2026-02 --alg ES256 \
  --active-from 2026-02-01T00:00:00Z
```

```json
{
  "kid": "2026-02",
  "alg": "ES256",
  "active_from": "2026-02-01T00:00:00Z",
  "private_key_secret": {
    "tenant_id": "90505c8a-23a9-4cdf-a26b-4e19f6a097d5",
    "election_event_id": "5b0c5f0e-3d0c-4d5e-9d5c-0d8a3c1f2b6a",
    "key": "notifier_signing_key-<tenant>-<election event>-notifier-example-2026-02"
  }
}
```

RSA keys are generated with 3,072 bits. Keys are read when the notifier
starts, so restart it after changing the bindings file.

### Reconciliation

```bash
notifier --config bindings.json reconcile --plugin notifier-example \
  --election-event-id 5b0c5f0e-3d0c-4d5e-9d5c-0d8a3c1f2b6a --output reconciliation.jws
```

The plugin gets every notification of the election event (ID, key, event,
status and delivery time) and returns the document, which the notifier writes
to the file.

### Metrics and logs

| Metric | Meaning |
|---|---|
| `notifier_events_consumed_total` | Voter events taken from the queue. |
| `notifier_events_rejected_total` | Messages dropped because they are not voter events. |
| `notifier_notifications_created_total{plugin}` | Notifications stored. |
| `notifier_delivery_attempts_total{plugin,outcome}` | Attempts. `outcome` is `delivered`, `retry`, `failed`, `expired`, `network_error`, `build_error`, `classify_error`, `plugin_error` or `unbound`. |
| `notifier_delivery_seconds` | Histogram of the time from storing a notification to its delivery. |
| `notifier_pending_notifications` | Notifications waiting. |
| `notifier_oldest_pending_seconds` | Age of the oldest waiting notification. |

Every attempt logs one line with the notification ID, plugin, attempt number,
HTTP status, code and outcome. Request bodies, URLs and voters are not logged.

## Writing a plugin

A plugin is a component of the `notifier-plugin` world in
`packages/notifier/wit/notifier.wit`. It decides which events produce a
notification, builds each request and reads each answer; the notifier signs
for it. [Writing a notifier plugin](./16-writing-a-notifier-plugin.md) builds one
step by step.

`packages/plugins/notifier-example` is a complete plugin: it notifies once
per voter, when `all_ballots_cast` is true. Build it with
[cargo-component](https://github.com/bytecodealliance/cargo-component):

```bash
cd packages/plugins/notifier-example
cargo component build --release
```

Copy the resulting `.wasm` to the notifier's plugins directory.

## Tests

The Windmill tests need a disposable PostgreSQL database with the migrations
of `hasura/migrations/backend-db` applied and the foreign keys of the
`sequent_backend` schema dropped: their fixture inserts an election without
its tenant and election event. To drop them:

```sql
DO $$ DECLARE r record; BEGIN
  FOR r IN SELECT conrelid::regclass AS tbl, conname FROM pg_constraint
           WHERE contype = 'f' AND connamespace = 'sequent_backend'::regnamespace LOOP
    EXECUTE format('ALTER TABLE %s DROP CONSTRAINT %I', r.tbl, r.conname);
  END LOOP;
END $$;
```

```bash
# Windmill: the vote's event and the relay (the database above, RabbitMQ)
CAST_VOTE_TEST_DATABASE_URL=… ELECTORAL_LOG_TEST_AMQP_URL=… cargo test -p windmill --lib \
  services::insert_cast_vote::voter_event_tests -- --include-ignored --test-threads=1

# Notifier: queue to mock endpoint (PostgreSQL, RabbitMQ)
NOTIFIER_TEST_DATABASE_URL=… NOTIFIER_TEST_AMQP_URL=… cargo test -p notifier \
  --test integration -- --include-ignored --test-threads=1

# Notifier: signing keys in the platform's secrets (PostgreSQL)
NOTIFIER_TEST_DATABASE_URL=… cargo test -p notifier --test secrets -- --include-ignored

# Notifier: the WASM host with the example plugin's component
NOTIFIER_TEST_PLUGIN_WASM=…/notifier_example.wasm cargo test -p notifier \
  --test wasm_plugin -- --include-ignored
```
