---
id: writing_a_vote_notification_plugin
title: Writing a vote notification plugin
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

A vote notification plugin holds the contract with one receiver of
[vote notifications](./15-vote-notifications.md): which voter events become a
notification, what is sent and how the answer is read. It is a plugin of the
[plugins manager](./10-tutorials/04-plugins-manager-guide.md), so it is built
and loaded like any other. `packages/plugins/vote_notification_example` is a
complete one to copy.

## The interface

The plugin's world imports the host's signing function, exports the common
manifest and exports the four hooks:

```wit
package plugins-manager:my-plugin;

world my-plugin {
    import plugins-manager:signing/jws;
    export plugins-manager:common/plugin-common;
    export vote-notification-key: func(input: string) -> result<string, string>;
    export vote-notification-request: func(input: string) -> result<string, string>;
    export vote-notification-response: func(input: string) -> result<string, string>;
    export vote-notification-reconciliation: func(input: string) -> result<string, string>;
}
```

Its manifest names the plugin and lists the four hooks. The name is what an
election event puts in the `plugin` field of its settings.

Each hook takes a JSON object in a string and answers with JSON in a string,
as the other hooks of the plugins manager do. `config` is the `config` of the
election event's settings, as it was written.

| Hook | Input | Answer |
|---|---|---|
| `vote-notification-key` | `event`, `config` | `{"key": "…"}` for a notification, `{"key": null}` for none. A key names one notification of the election event: its ID is made of the key, and a vote whose previous vote gave the same key sends nothing. |
| `vote-notification-request` | `notification_id`, `event`, `config` | `{"method", "url", "headers": [[name, value]], "body", "timeout_ms"}` |
| `vote-notification-response` | `status`, `headers`, `body`, `config` | `{"outcome": "delivered"}`, `{"outcome": "retry"}` or `{"outcome": "failed"}`, with an optional `code` for the first and the last and an optional `retry_after_secs` for a retry |
| `vote-notification-reconciliation` | `tenant_id`, `election_event_id`, `notifications`, `config` | The document itself |

An `event` is:

```json
{
  "event_id": "…",
  "type": "vote_cast",
  "tenant_id": "…",
  "election_event_id": "…",
  "election_id": "…",
  "voter_id": "…",
  "username": "…",
  "cast_at": "2026-01-02T03:04:05.678901Z",
  "all_ballots_cast": true
}
```

`all_ballots_cast` is true when the voter has a valid vote in every election
they have a ballot to cast in, as
[Vote notifications](./15-vote-notifications.md#when-a-voter-has-cast-all-their-ballots)
defines it. `event_id` is the ID of the vote and `cast_at` its time.

Each of `notifications` has `notification_id`, `key`, `event`, `status` and
`delivered_at`: the notifications the votes on record give, delivered or
not. `status` is the status of the vote's
[marker](./15-vote-notifications.md#the-marker) (`pending`, `delivered`,
`failed`, `expired` or `not_due`), or `null` for a vote without one. `delivered_at` is set for a delivered notification
only. A plugin that has no use for them can leave them unread, as the
example does.

What an error means depends on the hook:

- From `vote-notification-key`, the event is refused for good and no
  notification is sent. In a reconciliation, the vote is left out.
- From `vote-notification-request` or `vote-notification-response`, the
  attempt failed and the notification is retried after the backoff.
- From `vote-notification-reconciliation`, there is no document.

The request hook is called again for every attempt, so each attempt can be
signed again. The key hook can be called more than once for a vote, and
again for the reconciliation, so it must answer the same for the same event.
A request can be sent more than once with the same `notification_id`, so the
contract with the receiver must make repeats harmless.
Request and response bodies are text. The response body is cut at 64 KiB.

## Signing

`sign(payload, typ)` of `plugins-manager:signing/jws` answers with a compact
JWS of `payload`, a JSON object, signed with the active key of the election
event (see [Keys](./15-vote-notifications.md#keys)). The header carries the
key's `alg` and `kid`, and `typ` when one is given. Signing is available in
the request and reconciliation hooks only.

## Build and install

```bash
cd packages/plugins/vote_notification_example
cargo component bindings   # after changing the WIT files
cargo build --release      # wasm32-wasip2, set in .cargo/config.toml
```

The example keeps its contract in `src/contract.rs`, apart from the plugin
interface, so that it is tested natively. From `packages`:

```bash
cargo test -p vote_notification_example --lib
```

Upload the `.wasm` file under `plugins/` in the public bucket, or in the
private bucket when the contract must not be downloadable, and restart the
Windmill processes. Then name the plugin in the election event's settings.

## What a plugin cannot do

A plugin has no network access and never sees a private key. The host sends
the request the plugin asks for, with a timeout of at most 60 seconds, and
does not follow redirects.

The plugins manager offers every plugin its database transactions import. A
vote notification plugin has no use for it and should not import it.
