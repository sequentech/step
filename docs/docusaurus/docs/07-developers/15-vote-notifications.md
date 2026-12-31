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
pending notification, which is followed until it is delivered, refused or
given up (see [Delivery guarantee](#delivery-guarantee)). The
[reconciliation](#reconciliation) lists every notification the votes on
record give.

## Settings

The settings are in a column of the tenant's row,
`sequent_backend.tenant.vote_notification_settings`. Its value is a JSON
object, or the same JSON written as a string:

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
| `retry_window_secs` | How long a notification is retried, counted from its vote, from the later one that carries it, or from when it is [sent again](#sending-again). Default 86,400 (24 hours), at least 300 (5 minutes) and at most 10 years. |
| `keys` | The signing keys, without their private part (see [Keys](#keys)). |
| `webhook.endpoint` | Where notifications are posted: an `https` URL of a host with a public address (see [The endpoint](#the-endpoint)). |
| `webhook.issuer` | The `iss` claim: a name agreed with the receiver, not the realm's URL. |
| `webhook.audience` | The `aud` claim. |
| `webhook.retryable_unauthorized_codes` | Optional. The `code`s of the `401` answers that are sent again, for example `["bad_signature", "signature_expired"]`. Without it every `401` is sent again. |
| `webhook.trusted_certificates` | Optional. One or more certificates in PEM that the endpoint is trusted with, besides the public certificate authorities. For an endpoint whose certificate is self-signed or issued by a private authority. |

Unknown fields are refused. There is one configuration per tenant: it
applies to every election event of the tenant, and so do its
[keys](#keys).

No role can read or write the column through GraphQL. Only the actions of
the portal do, for an administrator with the `vote-notification-write`
permission, and they check what they save. So the settings are not in the
tenant's `settings`, which its administrators write whole. They are not in
the election event's annotations either, because those are copied into the
ballot styles the election event publishes, which voters download, nor in
its presentation, which voters can read.

Exporting a tenant's configuration leaves these settings out, as it does
the private keys: configure them in each environment.

An administrator with the `vote-notification-write` permission edits the
settings in the admin portal, under **Settings** > **Integrations** (see the
[administrator's guide](../02-election_managers/02-reference/user-manual/settings/settings_integrations.md#vote-notifications)).
The portal saves them with the `save_vote_notification_settings` action,
which refuses settings a notification could not be sent with: an unknown
field, a missing endpoint or one that is [not allowed](#the-endpoint), a
retry window under 5 minutes, a certificate that cannot be read or a new key
that is not in the tenant's secrets. An endpoint that is not allowed and a
short window are accepted when the policy is `disabled`, so that settings
stored earlier do not stop an administrator from turning notifications off.
The action replaces the settings whole. Import the keys first (see
[Keys](#keys)).

### The endpoint

The requests leave from inside the platform's network, so the endpoint has
to be outside it: an `https` URL of a host with a public address. Another
URL, or one that names an address that is not public, is refused when the
settings are saved. Nothing is sent to one that is already stored: the votes
[wait](#votes-that-cannot-be-notified-of-yet) until the settings are
corrected. When the URL names the host, its address is checked each time the
platform connects to it. One that is private, loopback, link-local or
reserved is not connected to, and the attempt is retried like any network
error, logged as `The endpoint has no public address`. No proxy is used,
since a proxy would connect to any address.

`VOTE_NOTIFICATION_RECEIVERS`, in the environment of Harvest and Windmill,
says which endpoints a deployment allows:

| Value | Endpoints |
|---|---|
| `public` | The ones above. The default, also for a value that is not in this table. |
| `any` | Also `http` ones and those in the platform's network: for development, or for a receiver deployed with the platform. |

An endpoint is verified like any HTTPS server: its certificate must be valid
for the endpoint's host and issued by an authority the platform trusts.
Verification cannot be turned off. For an endpoint with a self-signed
certificate, put that certificate in `webhook.trusted_certificates`, with
its line breaks written as `\n` in the JSON. The certificate must still name
the endpoint's host or IP address, and only this tenant's notifications
trust it.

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
applies to the next vote. A vote cast while they were off carries no
notification. When either policy is turned off, the votes still pending are
left without one too, at their next attempt. Turning notifications on again
does not send any of them, but an administrator can [send them
again](#sending-again). A voter who votes again once notifications are on is
notified of then, if their votes give a notification that was never sent.

What a voter's votes give is read each time their notifications are decided
on, so a change between `all-ballots-cast` and `each-election`, or of the
revote policy, applies to the votes still pending too. Change them before
voting starts: the receiver would otherwise get notifications of both kinds
for the same election event.

The election event's policies are in its presentation, like the event's
other policies, so they are exported and imported with the election event
and voters can read them. They hold nothing about the receiver.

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
| `jti`, `notification_id` | The notification's ID. It is made of the election event and the voter, of the election too with `each-election`, and of the vote for a later vote notified of under `every-vote`. It is therefore the same on every attempt, on a repeat and in the reconciliation. |
| `election_id` | The election the vote was cast in. Only with `each-election`. |
| `election_event_id` | The election event. |
| `realm` | The election event's Keycloak realm. |
| `voter_id` | The voter's username. |
| `voted_at` | When the vote that gives the notification was cast, in UTC. With `all-ballots-cast`, the vote that completed the voter; a later notification under `every-vote` has the time of its own vote. |

The request never carries the area, the ballot, its content or its tracker.

| Answer | Effect |
|---|---|
| `2xx` | Delivered. Final. |
| `429`, `5xx` | Sent again after the backoff (see [How it works](#how-it-works)), or after the `Retry-After` of a `429`, given as a number of seconds, when it is longer (an HTTP date is ignored). |
| `401` | Sent again after the backoff, since the next attempt is signed again. With `webhook.retryable_unauthorized_codes`, only when the answer's `code` is in the list; a `401` with another code, or with none, is then final, and an empty list makes every `401` final. |
| Any other `4xx` | Failed. Final, not sent again. |

A JSON answer can carry a `code`, which is logged with the attempt. An answer
whose body cannot be read counts by its status, except a `401`, which is sent
again. A network error or a timeout (10 seconds) is retried with the backoff.
Redirects are not followed. A delay the receiver asks for is capped at 15
minutes. The request is signed again for every attempt.

### What the receiver has to check

A valid signature says that the platform made the request for a tenant. It
does not say for which election event, nor that the request is new. The
receiver accepts a notification only when all of this holds:

| Check | Why |
|---|---|
| The header's `alg` is `RS256`. The receiver fixes the algorithm, instead of taking it from the header. | Otherwise a token with no signature (`none`), or one signed with the public key as if it were a shared secret (`HS256`), can pass. |
| The signature is valid for the public key that the header's `kid` names, among those the platform's operator handed over. A key, or the address of one, in the header itself is ignored. | Anyone can sign with a key of their own and send it along. |
| `iss` and `aud` are the ones agreed. | The tenant's keys also sign for the receiver it had before, or has next. |
| `exp` has not passed and `iat` is not in the future, with a minute's allowance for the difference between the clocks. | A request that someone recorded is not accepted later. |
| `election_event_id` and `realm` are those of an election event the receiver expects. | The keys, the issuer and the audience are the same for all the election events of a tenant. The notifications of a test event are signed like those of the real one. |
| `notification_id` was not received before. A repeat is answered with `2xx`, like the first, and changes nothing. | The same notification can arrive more than once, also days later when it is [sent again](#sending-again). |

The answer decides what happens next, so the receiver answers

- `2xx` only once it has stored the notification, since it is not sent again;
- `401` when another signature could pass the check, as when `exp` has
  passed;
- `429` or `5xx` when it cannot take the notification now;
- another `4xx` only when it will never take it.

Notifications can arrive in another order than the votes were cast in:
`voted_at` is the time of the vote.

## How it works

1. **The vote.** When the [policies](#turning-notifications-on-and-off) of
   the vote's tenant and election event turn notifications on, a vote is
   stored with a pending notification ([the state](#the-state)), in the same
   `INSERT` as the vote. Once the transaction is committed the
   `notify_voter` task is sent for the voter. A refused vote stores nothing
   and sends nothing. The vote stands whatever happens to the task.
2. **The decision.** The task decides for the voter, not for the vote, and
   one decision per voter runs at a time: it holds a lock of the voter
   (a PostgreSQL transaction advisory lock) while it reads all the voter's
   committed votes. When none is pending there is nothing to do. Otherwise
   it reads which notifications the voter's valid votes give:

   - with `all-ballots-cast`, one with the vote that finished the voter
     ([when a voter has cast all their
     ballots](#when-a-voter-has-cast-all-their-ballots));
   - with `each-election`, one with their first valid vote in each election;
   - with the revote policy `every-vote`, another with each valid vote after
     the one that gave it.

   Each notification is carried by one vote, whose row keeps the
   notification's ID and how it went. A notification that a vote of the
   voter carries already is not given to another. Each of the others goes to
   the vote that gives it or, when that one cannot carry it any more, to the
   newest of the voter's pending votes. The pending votes left are settled
   as `not_due`. So each notification is sent by one vote, whatever the
   order the votes are committed in and their tasks run.
3. **The request.** The task claims the vote that carries the notification:
   it moves its next attempt 2 minutes ahead, and releases the lock. It then
   builds the request, signs it, sends it outside any transaction and reads
   the answer. Meanwhile other decisions for the voter find the vote claimed
   and leave it.
4. **The outcome.** The task writes it on the vote, as long as the claim is
   still the one it took: `delivered`, `failed`, `expired`, or `pending`
   with the time of the next attempt. A voter with more notifications to be
   sent is then decided on again, until one of them has to be sent again:
   the endpoint may be down, and the review sends the ones left.
5. **Retries.** The next attempt is due after a delay as long as the
   notification's age, between 1 second and 15 minutes, minus up to half of
   it as jitter: the attempts are due about 1, 2, 4, 8… seconds after the
   vote, without counting them. A longer delay the endpoint asks for wins.
   Retries end when the retry window does: the notification is then
   `expired`. The age and the window are counted from the vote that gives
   the notification, from the one that carries it when that is later, or
   from when it is [sent again](#sending-again).
6. **The review.** The `review_vote_notifications` task of the Windmill beat
   runs every 60 seconds (`--review-vote-notifications-interval`). It finds
   the voters with a pending vote that is due: its next attempt's time has
   come, or it was never decided on and was cast more than 20 seconds ago.
   These are the notifications to be sent again, the votes whose
   confirmation was awaited, and the votes whose task could not be sent
   after the commit, was lost with the broker, or could not read or write
   the database. It sends the task of each voter, 300 a second and up to
   15,000 a run, less the tasks still in the queue; when these cannot be
   counted, it leaves the voters to the next review. The tenants take turns,
   each with the voters due the longest first, so a tenant whose receiver is
   down does not keep the voters of the others waiting. A task the review
   sends is dropped if no worker takes it within 90 seconds; a voter still
   due is found by a later review. Retries go out with the first review after
   they are due.

A task carries the election event, the voter's ID and their username. A
task the review sends carries no username: it is read from the identity
provider's database.

The notification task calls a system outside the platform, so it runs on the
communication queue, and a worker notifies a limited number of voters at once
([Capacity](#capacity)). It is acknowledged when it ends, so a worker that
stops with it leaves it to another worker. The review runs on the beat queue.

### The state

The state of a vote's notification is in four columns of `cast_vote`:

| Column | Meaning |
|---|---|
| `notification_status` | `pending`: not decided yet, or not delivered yet. `delivered`. `failed`: refused for good by the endpoint, or the voter has no username. `expired`: not delivered within the retry window, or the vote was not confirmed within it. `not_due`: the vote carries no notification. Empty: notifications were off when the vote was cast, or were turned off before it was delivered. |
| `notification_next_attempt_at` | While pending, when the vote is next due: the next attempt, the end of a claim, or the next look at a vote whose confirmation is awaited. Empty for a vote never decided on. |
| `notification_id` | The `notification_id` of the notification the vote carries. Empty when it carries none. |
| `notification_requested_at` | When the vote was due after it was last left pending to be [sent again](#sending-again). Empty when it never was. |

A state is written only while the vote's is still the one the writer read.
The columns hold no endpoint, request or answer, and the voters' Hasura
roles cannot read them. Why a vote carries no notification is in the log,
not in the vote.

The elections the voter's session was authorized for, when it was
restricted to some, are kept with the vote at cast, in the
`vote_notification` key of its `annotations`:

```json
{"authorized_election_ids": ["…"]}
```

A vote cast while notifications were off does not have them. The
[reconciliation](#reconciliation) lists what it gives.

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
- the elections whose ballot was first published for the area after the
  vote: the voter could not vote in them then. Publishing the ballots again
  changes nothing, since an election counts from its first publication;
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

### Votes that cannot be notified of yet

A vote that waits for an external confirmation (still in progress) is looked
at again after the backoff until it is valid or its retry window ends. It is
then `expired`, without a `notification_id`, and once it is confirmed it has
to be [sent again](#sending-again) to be notified of.

A vote that was discarded counts for nothing: a notification that only it
gave, and that is still to be sent, is not sent.

While the settings cannot be read, or name an endpoint that is not
[allowed](#the-endpoint), the voter's votes to be decided on wait 15 minutes
at a time. The ones whose retry window has ended when the settings are
corrected are then `expired`. While no signing key can be read, the attempt
is retried with the backoff.

### Delivery guarantee

A committed vote is never without its pending notification, and a pending
vote is followed until it is decided on:

- When the task cannot be sent after the commit (logged as `The vote
  notification task could not be sent` or `Timed out sending the vote
  notification task`), the broker loses it or the worker has too many, the
  notification is late, not lost: the first review that finds the vote more
  than 20 seconds old sends the voter's task.
- A notification that is not delivered within the retry window is given up
  (`expired`), and one the endpoint refuses for good is not repeated
  (`failed`). Both stay on the vote that carries them, are in the
  reconciliation, and can be [sent again](#sending-again) by an
  administrator.

What is not guaranteed is that a request is sent only once. The same
notification can arrive more than once, always with the same ID, so the
receiver must accept repeats by `notification_id`:

- A worker stops after sending and before writing the outcome, or the
  outcome cannot be written: the claim runs out and the voter is decided
  on again.
- An answer is lost on its way back.
- The database stops right after a state is written. The commit of a state
  does not wait for the disk, so that it takes nothing from the commits of
  the votes, and the states of the last second can be lost. The votes are
  not.

Every decision logs one line, `Vote notification attempt`, with
`election_event_id`, `policy` (the election event's
`vote_notification_policy`), `cast_vote_id` (the vote that carries the
notification), `notification_id`, `election_id` (when the notification names
an election), `http_status`, `code`, `error`, `retry_in_secs` and `outcome`:

| `outcome` | Meaning |
|---|---|
| `delivered`, `failed`, `expired` | As written on the vote. `failed` with the error `The voter has no username` when the receiver cannot be told about the voter. `expired` with the error `The vote was not confirmed within the retry window` when nothing could be notified of. |
| `retry` | To be attempted again in `retry_in_secs`. |
| `no_notification` | The voter's votes give no notification: they have ballots left, or no valid vote. |
| `waiting_for_confirmation` | Nothing is to be sent, and a vote of the voter awaits its confirmation. |
| `already_notified` | Nothing is left to be sent: every notification the voter's votes give was sent, was given up or has no pending vote to carry it. |
| `waiting` | The voter's notification is being sent, or is to be sent again later. |
| `nothing_pending` | The voter has no pending vote. |
| `disabled` | Notifications were turned off, or the tenant's settings were removed. |
| `superseded` | Another decision took the vote after the claim ran out: the outcome was not written. |
| `unknown` | The votes could not be read or written. They are as they were, and the review decides again. |

Request bodies, the endpoint and voters are not logged. Windmill exports no
metrics for notifications.

### Sending again

An administrator can send again the notifications of an election event that
were not sent, once what stopped them is solved. The admin portal does it
under **Settings** > **Integrations**, with the
`resend_vote_notifications` action, which needs the
`vote-notification-write` permission. Its `unsent` argument says which votes:

| `unsent` | Votes |
|---|---|
| `failed` | Their notification was refused for good, or the voter had no username. |
| `expired` | Their notification was not delivered within the retry window, or they were not confirmed within it. |
| `off` | Notifications were off when they were cast, or were turned off before they were delivered. Discarded votes are left out: the notification that one of them carried is sent with the votes its voter has cast since. |

The action is refused while the tenant's policy or the election event's is
off. It starts a task that leaves those votes pending again. The votes of
each voter are due 10 milliseconds after those of the voter before: those of
6,000 voters a minute, besides the votes that are being cast. Each review
sends all that are due by then, as any other, so reviews that run less often
send more of them at once. The task's log says how many votes and voters
there are and when the last voter is due. If the task fails, start it again:
it goes on with the votes that are left.

- The voters are decided on again, under the election event's policies as
  they are then. So a vote cast while notifications were off gives a
  notification only when its voter has cast all their ballots, or when it is
  their first in its election, as the policy says.
- A notification that was attempted before keeps its `notification_id`. It is
  sent also when the vote that carries it was discarded, if another vote of
  the voter gives it now, as when they were let vote again.
- The backoff starts again, and the retry window counts from when the voter's
  votes are due.
- A vote cast while notifications were off does not say which elections the
  voter's session was authorized for. With `all-ballots-cast`, a voter who
  was restricted to some of their area's elections is notified of only if
  they have a vote in all of them.

### Capacity

A Windmill worker notifies up to 500 voters of a tenant at once, each for as
long as the receiver takes to answer: at most 500 a second when it answers in
one second, 250 when it takes two. A task over that limit waits up to 5 seconds
and then leaves the voter to the review, so that the other tasks of the
queue, `send_template` and `process_cast_vote` among them, do not wait behind
a slow receiver. While the workers cannot keep up, notifications are late,
not lost: those of new votes wait behind the ones the review sends, for up to
the 90 seconds after which these are dropped.

After 20 requests in a row that have to be repeated, whether the receiver did
not answer or asked for it, the worker takes it to be down and tries one voter
at a time, until a notification is accepted or refused for good. It logs `The
vote notification endpoint is down` and `The vote notification endpoint is
back`. The review then sends the notifications the receiver missed, those of
up to 15,000 voters a minute.

The notifications of a worker hold up to 20 database connections, however
many are due, so that they do not take the ones that casting votes needs. A
connection that does not answer within 30 seconds is closed, as when the host
of the database is lost, and its voter is left to the review.

The usernames that the review's tasks do not carry are read with 5 more
connections, to the identity provider's database, before the voter takes one
of the 500 places. A username that is not read within 2 seconds leaves the
voter to the review: the notifications of the votes that are being cast do not
wait for that database.

Run enough workers for the votes expected a second and the time the receiver
takes. Autoscaling by CPU does not add them, since a task that waits for an
answer uses none. `--prefetch-count` does not limit a worker's notifications:
RabbitMQ does not apply it to quorum queues. It does to classic ones, as in
the development environment, whose worker notifies one voter at a time.

## Keys

Each tenant has its own keys, which sign for all its election events, so the
receiver has to [check the election
event](#what-the-receiver-has-to-check) of each notification. Keys are
`RS256`: RSA of at least 2,048 bits; 3,072 bits are recommended. The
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
vote. An entry is listed whether or not its notification was delivered.
Usernames are read from the identity provider's database; a voter without one
is left out, with a warning in the log. Its IDs are the ones the
notifications carried.

The document does not say which notifications were delivered. That is in
the [state](#the-state) of the voter's votes, by the notification's ID.

The elections a session was authorized for are read from the vote's
annotations. A voter whose vote does not name them is taken to have been
authorized for all the elections of their area.

## Status

The `vote_notification_status` action, which the admin portal shows under
**Settings** > **Integrations**, counts the votes of an election event by
the status of their [notification](#the-state): `pending`, `delivered`,
`failed`, `expired`, `not_due` and, for those without a status that were not
discarded, `off`. It also gives the time the oldest pending vote was cast. It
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

The [endpoint](#the-endpoint) of a tenant configured earlier can be one that
is not allowed any more. Its votes then stay pending until the endpoint is
changed, the deployment allows it or notifications are turned off.

Upgrade such a tenant when none of its votes is pending. The review of the
new version leaves without a notification the pending votes of an election
event whose notifications are off, until they are [sent
again](#sending-again).

Four migrations add [the state](#the-state) to `cast_vote`:

- `1796400000000_cast_vote_notification_columns` adds `notification_status`
  and `notification_next_attempt_at`, and copies the state of the votes cast
  while it was kept in their annotations. Their pending votes are decided on
  by the next review.
- `1797933600000_cast_vote_notification_id` adds `notification_id`. The
  votes settled before it have none, so a voter who was notified of then and
  votes again is notified of once more, with the same `notification_id`.
- `1797940800000_cast_vote_notification_due_by_tenant` builds
  `idx_cast_vote_notification_due_by_tenant`, a partial index on the pending
  votes. The review's scan reads each tenant's votes apart with it.
- `1798639200000_cast_vote_notification_requested_at` adds
  `notification_requested_at`.

The first three hold the table while they read all of it: with many votes,
run them while there is no voting and no tally. All give up after waiting 5
seconds for the table, and can be run again. Rolling them back writes the
states into the annotations of the votes, where the migrations find them when
they are applied again, without the times in `notification_requested_at`.

`1798632000000_ballot_style_area_election_index` builds an index on
`ballot_style`, which tells when an election was first published for an area.
No ballot can be published while it is built. Voters read theirs meanwhile.
It gives up after waiting 5 seconds for the table too, and can be run again.

`1798635600000_tenant_vote_notification_settings` moves [the
settings](#settings) out of the tenant's `settings`, where they were under
`vote_notification`, into their column. Rolling it back puts them back.

While the policy of every election event is `disabled`, a deployment can
update Hasura, Harvest and Windmill in any order: casting a vote names none
of the new columns. Where an election event has another policy, also when its
tenant's is `disabled`, upgrade while voting is closed and no notification is
pending: its votes read the tenant's settings from the new column. Before the
migration an updated Harvest refuses all of them, and after it an earlier
Harvest or Windmill finds no settings and takes the notifications to be off.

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

# Notifications sent again
cargo test -p windmill --lib \
  services::vote_notifications::resend_tests -- --include-ignored --test-threads=1

# Reconciliation
cargo test -p windmill --lib \
  services::vote_notifications::reconcile_tests -- --include-ignored --test-threads=1

# The state on the votes and the review's scan
cargo test -p windmill --lib \
  services::vote_notifications::review_tests -- --include-ignored --test-threads=1

# All of them, with the unit tests
cargo test -p windmill --lib \
  vote_notifications -- --include-ignored --test-threads=1
```
