---
id: vitrine
title: Vitrine Transparency Logs
sidebar_label: Vitrine
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Vitrine transparency logs

[Vitrine](https://github.com/sequentech/vitrine) is Sequent's
data-transparency toolkit. An election event can publish its ballots and its
milestones in Vitrine transparency logs: voters get a receipt that their ballot
is in the log, and observers and auditors can check that everyone is shown the
same log. This page describes how step's backend uses Vitrine, how a deployment is
configured, and how to run Vitrine in the development environment. The
integration's design is `docs/step-integration.md` in Vitrine's repository;
the formats are in its `specs/` directory.

Step depends on no Vitrine Rust crate. Its backend talks to the `vitrine-log`
sidecar over HTTP and encodes the log entries itself, and its tests check that
encoding against Vitrine's test vectors. The portals and the ballot verifier
make every check with the vendored `@vitrine/verify` package, in the browser;
the backend makes none for them.

Transparency never blocks voting: no Vitrine failure fails a cast. The one
Vitrine check that stops the booth is its check of the election's
configuration before it encrypts a ballot.

## Overview

An event's transparency mode, `presentation.transparency`, is `disabled` (the
default, also when the key is absent), `public` or `private`. A transparent
event has two logs on the sidecar:

| Log | Profile | Entries | How they arrive |
| --- | --- | --- | --- |
| `ballots` | `vitrine/election/ballots/v3` | One per accepted ballot and stage: `received` at review, then `cast` or `audited` (a direct cast writes `received` and `cast` together) | The ballot box writes the entry to the log's queue in the event's electoral-log database, in the transaction that stores the ballot or its step. |
| `events` | `vitrine/election/events/v1` | Each election's configuration, `voting-opened`, `voting-closed`, and a milestone when a tally completes and when results are published | Windmill posts signed statements to the sidecar's `POST add`, with the log's submission token. |

Witnesses co-sign the logs' checkpoints. The event's trust policy names the
logs, their keys, the witnesses and the quorum of witnesses that a receipt
needs. Step drafts the policy, the Electoral Board seals and signs it, and
step installs it in both logs.

In a public event, anyone can read the logs. In a private event, only the
policy's auditors can read them, and voters reach their receipts through
Harvest. Vitrine's log engine doesn't run private logs yet, so for now only
public events work end to end.

## Architecture

### Where things are stored

- **`presentation.transparency` and `presentation.vitrine`**, in the election
  event's `presentation`, hold what voters read: the policy ID, the sealed
  policy (public events only), and each log's URL and origin. They never hold
  a token, a secret or a private key.
- **`presentation.hub_updates`**, in the same `presentation`, holds the two
  switches of the Transparency tab's **Updates from hubs**: `confirmation` and
  `cast_email`, each `"on"` or `"off"`. A switch that is absent is on, so
  events from before the setting offer hub updates. The admin portal writes
  them with the permission `election-event-write`, and the trigger below does
  not guard them: they only decide what voters are offered, and can change at
  any time.
- **`presentation.authority_contact`**, in the same `presentation`, holds the
  election authority's contact as the admin typed it in the Transparency tab:
  up to four text values, `name`, `email`, `phone` and `url`. Windmill drafts
  the policy's `contact` lines from it (see the draft policy below). The admin
  portal writes it with `election-event-write`, checks each value by the
  policy's syntax before it saves, and shows the fields read-only once voting
  has opened. Nothing else reads it: voters see the contact only from the
  pinned policy.
- **`sequent_backend.vitrine_log`** holds each log as the sidecar created it:
  its name on the sidecar (`<tenant id>/<event id>/<log>`), its log ID and
  instance ID, origin, URL and keys, the `events` log's submission token, the
  log's acknowledgement of the policy, its witness enrolment note, and when it
  was frozen. Hasura doesn't track this table, because of the token: only
  Harvest and Windmill read it.
- **`sequent_backend.vitrine_event`** holds the uploaded signed policy and its
  ID, and the salt of a private event's draft.
- **`sequent_backend.vitrine_statement`** holds the statements that Windmill
  logged in the `events` log, with their entries, leaf hashes and, once a
  checkpoint that meets the quorum covers them, their receipt chains.
- **`vitrine.queue_<log id>`**, in the event's electoral-log database, is the
  `ballots` log's queue. The sidecar creates it and its `vitrine` schema; the
  ballot box only inserts into it.

The trigger `guard_election_event_transparency_update` refuses Hasura updates
of `presentation.transparency` and `presentation.vitrine` once voting opened in
the event. Harvest and Windmill enforce the same lock themselves.

### Making an event transparent

The election event's Transparency tab uses three Hasura actions, all handled
by Harvest and allowed with the permission `election-event-transparency-tab`:

1. **`enable_transparency(election_event_id, mode)`** sets the mode to
   `public` or `private` while voting hasn't opened. It refuses `public` while
   any election has `num_allowed_revotes` other than 0: a public `ballots` log
   shows a coercer whether a voter cast another ballot after the one they
   watched, so voters must be able to vote again as often as they need. It
   creates the `ballots` and `events` logs with the sidecar's
   `POST /admin/logs`, in the event's electoral-log database, and stores them.
2. **`get_transparency(election_event_id)`** returns the mode and why `public`
   is refused, whether the mode is locked, the sidecar's view of the logs and
   their status, the draft policy, the uploaded policy and its ID, the logs'
   enrolment notes, and the explorer URL of the policy.
3. The Electoral Board seals the draft with Vitrine's CLI (`vitrine policy
   seal`), and its authorities sign it as the policy's `sign` line requires.
4. **`upload_transparency_policy(election_event_id, signed_policy)`** checks
   that the policy is for this event, its mode and its elections, and installs
   it in both logs with `PUT /admin/logs/<name>/policy`. The sidecar refuses a
   policy that isn't sealed or isn't valid. Harvest stores the policy, its ID
   and each log's acknowledgement, and fetches each log's witness enrolment
   note with `GET /admin/logs/<name>/enrolment`.
5. The witnesses' operators post the enrolment notes, which the Transparency
   tab shows, to their witnesses. Until a witness has a log's note, it doesn't
   co-sign that log. In development, Harvest posts them itself (see
   `HARVEST_VITRINE_DEV_WITNESS_ADMINS` below).

### Casting a ballot

```mermaid
sequenceDiagram
    participant P as Voting portal
    participant H as Harvest
    participant DB as Event database
    participant S as vitrine-log
    P->>H: insert_cast_vote
    H->>DB: ACCEPT_WITH_VITRINE: the ballot and its entry, in one transaction
    DB-->>H: accepted, with the entry's leaf hash
    S->>DB: sequences the ballots log's queue
    H->>S: wait for the leaf hash, over HTTP/2 cleartext
    S-->>H: a receipt, a promise, queued, or an error
    H-->>P: InsertCastVoteOutput, with vitrine
```

- **The entry.** Harvest casts through Windmill's `insert_cast_vote`, which
  computes the ballot's `accepted_at` once, in whole seconds, and binds it as
  a parameter, so that the stored ballot and its `election/v1` entry agree.
  `ACCEPT_WITH_VITRINE` stores the ballot and inserts the entry into
  `vitrine.queue_<log id>` in the same transaction, and returns the entry's
  leaf hash.
- **Idempotent casting.** A retried cast with the same `ballot_id` from the
  same voter, in the same election, returns the original acceptance: the same
  stored ballot, the same entry and the same receipt. The same `ballot_id`
  from another voter is still refused.
- **The receipt.** Harvest then waits for the entry's receipt on the sidecar's
  internal listener (`GET <log>/wait/<leaf hash>?timeout=600`), within a
  budget of 800 ms. `InsertCastVoteOutput.vitrine`
  is null when the event's transparency is disabled; otherwise it has a
  `kind`, a `text` (data for the portal, never shown as is) and, for `queued`
  and `unavailable`, a `reason`:

  | `kind` | `text` | When |
  | --- | --- | --- |
  | `receipt` | The receipt | The log sequenced the entry within the budget. |
  | `promise` | The promise | The log promised to sequence it within the policy's `mmd`. |
  | `queued` | The entry, in base64 | The log hadn't sequenced it when the wait ended. |
  | `unavailable` | The entry, in base64, if there is one | Something went wrong: the cast still succeeded. |

  The reasons are `queued`, `unknown-entry`, `rejected`, `frozen`, `busy`,
  `log-unavailable`, `timeout`, `unreachable`, `breaker-open`,
  `bad-response`, `not-queued` and `no-log`. The portal asks for the receipt
  later with the entry.
- **The circuit breaker.** After 5 failures in a row that show a sick sidecar
  (`busy`, `log-unavailable`, `timeout`, `unreachable` and `bad-response`),
  Harvest stops calling it for 30 seconds, so that casts lose no time. Then
  one cast tries again: its success closes the breaker, its failure opens it
  for another period.

### Receiving at review, then casting or auditing

With the event's **Receipts signed by the ballot box** setting, a ballot goes
through the `ballots` log in steps, each its own entry with a `stage`:
`received`, then `cast` or `audited`. The profile's rules check that a ballot
has one entry per stage, is cast or audited but not both, and that a `cast` or
`audited` entry follows a `received` one.

- **Receive** (`POST /receive-ballot`). When the review screen opens, the
  portal sends the voter-signed ballot and, in a public event, `head0`: the
  newest checkpoint of the `ballots` log that it verified, as checkpoint note
  text, sent only when one verifies within 2 seconds. Windmill runs the cast
  checks and the per-voter limit (below), computes the ballot's Tracking ID
  v3 (below), stores the ballot and its tracking values in
  `ballot_box_received` and queues its `received` entry in the same
  transaction, then answers with the ballot box's signature
  (`step/ballot-received/v1`), `tracking`, and the log's receipt, promise,
  queued entry or reason, as for a cast. The portal turns **Cast ballot** on once it has
  checked the signature and, with transparency on, the log's receipt or
  promise for the `received` entry it computes itself. A queued entry or a
  log it cannot reach leaves the signature, and the portal asks the log
  again. The monitors keep the promise, so a log that breaks it is caught
  without the voter.
- **Cast** (`POST /cast-ballot`). The same voter key signs the cast of the
  receipt key the ballot box signed at review (`step/ballot-cast/v1`); the
  ballot is not sent again. Windmill
  stores the cast vote, marks the received ballot cast and queues the `cast`
  entry in one write, and signs a cast receipt
  (`step/ballot-cast-receipt/v1`). The portal checks the receipt or promise
  for the `cast` entry before it opens the confirmation screen. The same
  signature again is a retry and gets the same receipt.
- **Audit** (`POST /audit-ballot`). Auditing a received ballot is one
  `audit_ballot` call: it queues the ballot's `audited` entry and stops it
  from ever being cast. Nothing secret goes to the ballot box, and Step
  publishes no audited ballot. The portal encrypts each ballot with
  randomness derived from a 32-byte seed that stays in the page:
  `r_i = Scalar::from_bytes_mod_order_wide(SHA-512("step/ballot-randomness/v1" || seed || u32be(i)))`.
  Only the audit screen shows the seed, in a QR code for a second device
  (see the ballot verifier below). The `audited_content`,
  `audited_tracking_id` and `published_audited_ballots` columns are gone.
- **A reload** drops the key that casts the ballot. The portal keeps a
  marker (no key and no choices) once the ballot box has the ballot, and after
  a reload the review screen says **Your ballot was not cast** and offers
  **Back to my ballot**.

Telephone voting has no voter device to check a receipt, so it keeps casting
directly through `insert_cast_vote`, which queues the `received` and `cast`
entries together.

### Vitrine format v2

Step uses Vitrine's format v2 (Vitrine `1d0440b`, vendored SDK in
`packages/vendor-npm/VITRINE_COMMIT`). Every Vitrine signature is ML-DSA-44
(FIPS 204): checkpoint cosignatures are C2SP `0x06` lines and other notes use
Vitrine's note type `T`. A log has one key, a `0x06` vkey named by its origin:
its line on each checkpoint is the log's signature, and its timestamp is the
checkpoint's log-time, so policies (`vitrine/policy/v2`) have no `log-time`
lines and `vitrine_log` no `log_time_vkey`. The log signs its other notes with
the note-type twin of that key. Authorities, auditors, monitors and blinded
keys are note keys (`T`); witnesses, hubs and hub witnesses are `0x06` keys.
Private keys are `PRIVATE+KEY+<name>+<key ID>+<base64 of type and 32-byte
seed>` (`vitrine-log keygen [--cosigner]`). Step signs and verifies with the
RustCrypto `ml-dsa` crate (Apache-2.0 OR MIT); the browser apps use the
vendored SDK's `@noble/post-quantum` (MIT). The BLS12-381 VRF of the Tracking
ID is unchanged, and it is not post-quantum.

Sizes grow with ML-DSA: a public key is 1,312 bytes and a signature 2,420
bytes, so a checkpoint with 16 witnesses is about 56 KB and a policy up to
256 KiB. A log has at most 16 witnesses, and a hub at most 16 hub witnesses.
Windmill reads a head0 note of up to 59,907 bytes (Vitrine's
`MAX_CHECKPOINT_NOTE`: the log's line and 16 witnesses with the longest names),
and the ballot box stores head0 reduced to the log's own line (about 3.4 KB,
`head_note`, at most 16 KiB).

A `vitrine-log` sidecar refuses to start on a database that still holds
format v1 data ("purge required"), before it applies any migration. Format v2
is a clean break: in development, drop the sidecar's database (and its keys,
policy and witness state) and provision again. A log refuses (422) an entry
whose pinned head is not a checkpoint it signed at that size, has another
root, or is dated before it signed it; on a `queue` log, Windmill's, the
monitors check that rule instead. A receipt chain of a `received` entry
without a `head0` block shows an `entry-head0` step that is not checked
(`head0-missing`); the voter's device keeps head0 in its own chain.

Format v2 slice 2 adds, without changing any of these formats: short
receipts (a `vitrine/landmark-receipt/v1` of about 1 KB against the landmark
the log signs at the end of each epoch, ready after the epoch plus
`cosign-max`; Vitrine's explorer and extension fetch it, and the voting
portal says when it will be ready next to "Save receipt"); keyed mirrors
that cosign the epoch checkpoints they hold ("Held by mirrors"); the
checkpoint archive's trimming (sizes past the window that are not kept
answer 410); answers to monitor reports; and a WAICT integrity manifest
derived from each logged release (`vitrine release waict`). The portal's
"Save receipt" saves the chain without its hub layers (about 28 KB instead
of about 358 KB); a check fetches them from the log again. "Save evidence"
keeps every layer. In production, the static hosting of a logged release
sends `Integrity-Policy: blocked-destinations=(script)` and
`Integrity-Policy-WAICT-v1: max-age=0, mode=report, manifest="<path>"`, and
serves the derived manifest at that path; neither header blocks a page.

### Tracking ID v3

The `ballots` log's profile is `vitrine/election/ballots/v3`, and its
Tracking ID is Vitrine's Tracking ID v3 (Vitrine's `specs/entry.md`, section
4.1.1). The ballot box, not the device alone, fixes it, so a device can't try
ballots offline until two share a short ID:

1. The device commits to its ballot and to head0:
   `c = SHA-256("vitrine/ballot-commit/v3" || opaque8(event_id) || opaque8(election_id) || u8(1) || opaque8(ballot hash) || opaque16(voter key DER) || u64(head_size) || head_root)`,
   where the suite is 1, the ballot hash is `hash_ballot` hex-decoded (32
   bytes), and the voter key may be empty.
2. Windmill keeps the device's head0 if the log's own dated `0x06` line
   verifies and its log-time is at most 600 seconds old,
   or the frozen pre-quiet checkpoint during a quiet period; otherwise it uses
   the log's latest checkpoint. It proves `c` with the event's VRF key, a
   BLS12-381 key in the vault at `boards/{board}/vrf`, created with the
   policy draft (`VITRINE_VRF_KEY_FILE`, a hex file, overrides it in
   development, and only together with `VITRINE_DEV_PREVIEW=1`). The
   draft's `vrf ballots bls12-381 <key>` line seals the public key, and
   successor policies keep it.
3. The answer's `tracking` is `{suite, tracking_id, commit, head_size,
   head_root, head_time, head_note, vrf_proof, short_len}`, where
   `head_note` is head0's checkpoint note reduced to the log's own line,
   which the device keeps in its receipt chain's `head0` block:
   `tracking_id` is the full ID, 52 Crockford characters without dashes,
   `ballot_id = SHA-256("vitrine/ballot-id/v3" || c || SHA-256("vitrine/vrf-output/v1" || proof))`.
   The `received` entry carries the suite, commitment, head0's size, root and
   time and the proof as its tail (no signatures: the note stays outside the
   entry), and `ballot_box_received` and `ballot_box_ballot` store them with
   the note (`suite`, `tracking_id`, `vrf_commit`, `head_size`, `head_root`,
   `head_time`, `head_note`, `vrf_proof`).
4. A retry of the same ballot gets the stored values, so the same ID.

With no usable head (the device's head0 and the box's own checkpoint both
missing or stale outside a quiet period) or no readable VRF key, the box
stores nothing and refuses with the retryable `tracking-unavailable` (harvest
answers HTTP 409); the portal asks the voter to try again. The same request
is idempotent. A retry of a ballot stored before this rule without an ID gets
one: the row is updated and its `received` entry is logged at the retry's
time (`ballot_box_received.tracked_at`). The receipt-less cast (receipts
disabled) follows the same rule, and `insert_cast_vote` then answers the
same `tracking` object, which the portal checks before it shows the code.

**What the review screen shows.** Until the answer checks, the review screen
says **Getting your code…** where the Tracking ID goes. The portal runs the
SDK's `verifyTrackingAnswer`: head0's note with the log's own line, and its age (at most 660
seconds old and 60 seconds ahead of the device's clock, or the frozen head of
a quiet period), head0 no smaller than the one it sent, `c` from its own
ballot, the proof under the policy's `vrf` key and the ID. Only then does it
show the code. The check fails closed: when the pinned policy has a `vrf`
key and the answer is missing or doesn't check, the screen shows a problem
and no code, and the voter can still cast, since transparency never blocks a
vote. With transparency on but no pinned policy the code is shown as
unpinned. Format v2 policies always have a `vrf` key. With transparency off the
portal checks the answer without a key.

**The short ID** is 8 characters (two groups) while head0 has fewer than
2^20 (1,048,576) entries, and 12 (three groups) from then on. Its length is
fixed with the ID, and every screen, the locator, the receipt and the
emails show the same one.

**The per-voter limit.** `max_received_ballots` in the election event's
presentation, 20 by default, caps the ballots one voter sends to the ballot
box in one election. Retries of the same ballot don't count, and only
ballots not cast count (status `received` or `audited`), so revoting is
never blocked. Over it, `receive_ballot` refuses with `too-many-received`.
Each new Tracking ID costs a logged `received` entry, and the limit bounds
how many a device can try.

### Statements in the `events` log

Windmill beat runs `schedule_vitrine_statements` every 15 seconds (the beat
option `--vitrine-statements-interval`). It queues `log_vitrine_statements`
for each transparent event with statements to log or receipts to keep. A
status change that opens or closes voting in a transparent event queues a run
at once. A run logs, in this order:

1. When the event's first election opens: a `vitrine/config/v1` statement for
   each election, then the `voting-opened` milestone, with a `config` line per
   election that names its config entry's leaf hash. Step can publish an
   election's ballots again until voting opens, so its key and ballot styles
   are final then.
2. When a tally completes and when results are published: a milestone,
   `tally-completed` or `results-published`.
3. When the event's last election closes: `voting-closed`, with each
   election's ballot count.

A config statement names the hashes that the booth compares before it
encrypts:

- `key`: the base64 SHA-256 of the election public key's bytes, as the booth
  encrypts to it.
- `styles`: the base64 SHA-256 of the concatenation, in ascending byte order
  and without repeats, of the 32-byte SHA-256 digests of the election's ballot
  styles, each over the exact text that the voting portal receives. Two areas
  with byte-identical styles give one digest.
- `release`: `sequent/voting-portal <version>`, from
  `WINDMILL_VITRINE_PORTAL_VERSION`. The deployment sets it and the portal's
  `APP_VERSION` from one value.

Windmill signs each statement with the operator's `authority` key and stores
it before it submits it, so that every retry submits the same bytes. It then
waits for the entry's receipt (`GET events/wait/<leaf hash>`), upgrades it to
a checkpoint that meets the policy's quorum, and stores the receipt chain.

Vitrine has one voting window per event, spanning all its elections, while
step can open, pause and close elections separately. So pausing writes
nothing, an election's ballots can't be published again after
`voting-opened`, and a transparent event can't reopen after `voting-closed`.

### What voters' booths get

Two more Hasura actions, for voters:

- **`vitrine_voter_context(election_event_id, election_id)`** returns what the
  booth must hold before it encrypts: the mode, the policy and the `ballots`
  log's acknowledgement of it, the election's config statement and the
  `voting-opened` milestone (each with its entry and receipt chain, or null
  until Windmill logged it), the hex SHA-256 of each of the election's
  distinct ballot styles, sorted, and the release.
- **`vitrine_voter_forward(election_event_id, route, body, hub)`**, for
  private events only, forwards `upgrade`, `opening` and `policies` requests
  to the sidecar's internal voter routes. `upgrade` and `opening` require a
  receipt or promise owned by the logged-in voter; `opening` also names a hub.
  `policies` requires an authenticated voter of the event, an empty `body`
  and no `hub`. Harvest supplies the server administrator bearer and voter
  identity to the sidecar; neither is exposed to the browser.

The private version-1 policy-proofs frame supplies supplemental inclusion
only. It cannot establish that no policy entries were omitted, their earliest
quorum times, complete discovery freshness or automatic successor adoption.
The SDK therefore retains the independently accepted history and leaves
those claims pending even for an authentic selective frame. A full private
events prefix is never forwarded to voters. Public discovery can check a
complete prefix for absence and order; a new candidate still needs a separate
earliest-quorum proof before adoption.

### What the portals show

The admin portal's Transparency tab follows Vitrine's design board for the
event's overview. It shows only what `get_transparency` returns, and says
"Not reported" for the rest instead of guessing:

- **The record's health** comes from the stored policy, the logs' reported
  alerts and their witnesses: it is healthy unless the stored policy is
  invalid, a log runs under another policy ID, or a log or witness reports an
  alert.
- **Figures** the sidecar reports: the entries in the logs' witnessed
  checkpoints, the sequencer queue and how long its oldest entry has waited,
  and when an app hub last received an anchor. Not reported: the accepted
  rate, the receipt time, the browser layer, overdue promises, evidence
  reports, the booth release and which milestones the record holds.
- **Witnesses, hubs, monitors and redactions** come from the sealed policy,
  with each witness in its worst state across the event's logs.
- **Visibility** is the mode the logs were created with, locked once voting
  opened. The draft, upload and enrolment workflow stays below the overview.

The voting portal's flow stays as it is, with additions when the event's
transparency is on: a check mark next to the Tracking ID, the name the voter
sees for the ballot's ID (`ballot_id` in the API and the database), and a tag
that says **Not cast** or **Cast**. The Tracking ID is the Tracking ID v3
above, written in Crockford base32 in hyphenated groups of four, as in
`FTBE-MHRX-71J7-…`. The short ID is its first two groups, or three once head0
has 2^20 entries. On a log without a `vrf` key the ID is the earlier one: the
first 32 bytes of SHA-512 over `step/ballot-id/v2`, the ballot's hash and the
voter key's DER (empty without a key), each length-prefixed. Voter pseudonyms use a colon instead (`K7QM:2XWD`), so the two
never read as each other. A lookup ignores case and hyphens, reads `I` and `L`
as `1` and `O` as `0`, and needs at least 8 characters. A short ID finds
ballots and never proves one is the voter's: when it fits up to 5 ballots they
are listed, each with its full ID, and above that the page asks for the third
group (four more characters). Where the event is public, the browser asks a
log server or monitor of the policy for the whole bucket of ballots whose
Tracking ID starts with the first 3 characters, with
`GET <server>/lookup/<log>/tracking-bucket/<3 characters>`, and keeps the ones
that share the typed groups itself, so no server learns which ballot was
looked for. A server that has no such route (404) is skipped, and when none of
the policy's servers has it, the lookup that sends the typed ID to the
election's server takes over, and the page says that this server sees the exact
ID. A voter who then opens one of the listed ballots does send its ID to that
server, to get the ballot's content. On
the review screen the ID sits in
a box next to the title on a wide screen. The check mark shows how far the
receipt's check has got: not cast yet on the review screen, then checking, in
the public record, confirmed by witnesses, verified, late or problem. The worst
step wins, and it is blue only when every tier the policy uses is verified.
Selecting it opens a dialog with the short and full ID and three steps: in the
public record, confirmed by witnesses and anchored publicly. The dialog also
has two states for an audited ballot: the audit screen's Tracking ID box opens
it as auditable, tagged **Audited**, and Step doesn't use audit failed today. Contradicting signed proofs, or a
required receipt that never came, show as a problem, and never turn an accepted
cast into a failed one. The portal keeps no receipt or Tracking ID in the
browser. In an event with public transparency the election list asks Harvest
for the voter's own ballots (`ballot_box_own`, by the voter's ID or pseudonym,
as a revote finds the earlier ballot) and checks the cast one against the log,
so it says **Ballot cast** with the check mark, which opens the same dialog;
otherwise it says **Voted**. **Click to Vote** is off once the voter cast every ballot an open election
allows. The ballot tracker, Ballot Tracking, shows the whole receipt, for a
ballot found by its short or full Tracking ID, and the ballot's record in a
viewer that expands, copies and saves it. The ballot status dialog and the
tracker let the voter save the receipt chain file; the portal stores none.
For an audited ballot the tracker says **Opened only on the voter's
device**: Step publishes no audited ballot, so nobody else can open it.

**The public part.** Without a token, the public ballot locator
(`locate_ballot`) answers for audited ballots only, and with `public_part`
only when exactly one ballot matches: `{version: 1, suite, ballot_hash,
hashable_ballot, ballot_style, voter_signing_pk, tracking}`, with the voter
key as base64 DER. That is everything needed to recompute the ballot hash,
`c` and the Tracking ID, and to check the `received` entry; it never
includes the voter's signature or a plaintext. With the voter's token the
locator still returns the content of the voter's own cast ballot.

### A hub's ballot verifier

A hub whose policy line `hub-ballot-verifier <name> <url>` names a ballot
verifier runs Step's ballot verifier app there. An audited ballot reaches it
from the voter's own device, by QR code. The audit screen alone shows a QR
code of

`<url>audit#v1.<base64url payload>`

where the payload is 145 bytes: `0x01`, the tenant, event and election UUIDs
(16 bytes each), the 32-byte ballot ID, the 32-byte seed and the 32-byte
policy hash. The fragment never reaches the hub's server, and the seed is
nowhere else: not on the ballot box, in the log, the email or the PDF. The
screen lists the policy's hubs that have a verifier as tiles, in a random
order, and choosing one retargets the QR code. **Save file** saves the same
data as `ballot-audit-<short ID>.json` for a device without a camera, and
**Open <hub> on this device** is offered as the weaker choice, since a
dishonest device would also check its own ballot.

The verifier needs no login. It uses the election's policy only if it is
pinned or in the event's public config with the payload's policy hash. It
finds the ballot in a bucket of the ballots log, proves its `audited` entry
with the log's receipt, and reads the events log for successor policies.
Then it takes the ballot's public part from the public ballot locator (at
most one lookup every 200 ms per address) and checks, in order, that
`hashable_ballot` hashes to `ballot_hash`, that `tracking` passes
`verifyTrackingAnswer` for this ballot, and that the ballot opens with the
seed. Only then does it decode the ballot in the browser, for the voter to
compare with what they chose. It never fetches or decodes a cast ballot.
The old `audited#id=` link no longer opens a ballot: it says to scan the code
on the voting screen. Nobody can check an audited ballot without the QR code
or the file, so a voter who wants someone else to check theirs must share
it. The verifier's `global-settings.json` can
name the hub (`HUB_NAME`, its name in the policy) for the page's header, and
the voting portal (`VOTING_PORTAL_URL`) for "Back to the voting site".

### Updates from the policy's hubs

A hub that the policy gives a site (`hub-explorer <name> <url>`) can tell a
voter by email when their ballot is confirmed and counted. Step never takes the
voter's address: it sends the voter to the hub's site, where they enter it and
choose what to watch. Every hub with a site is offered equally, in a random
order, with no default and no label that ranks one above another. The link
into a hub is `<hub-explorer url>#policy=<sha256:hex>&watch=<base64url receipt>`
when the portal holds the receipt, and `<hub-explorer url>#policy=<sha256:hex>&watch-id=<full Tracking ID>`
when only the Tracking ID is known (the receipt PDF and the cast email). The
payload sits in the fragment, which a browser never sends to the hub's server.

- **The confirmation page** shows an optional "Get email updates" section,
  after the actions and with no box, when `hub_updates.confirmation` is not
  `off`, the event is transparent, the policy has a hub with a site, and the
  voting portal is not the kiosk. Each hub is an equal tile with its name and
  who runs it. The order is drawn once for each visit. The payload is the receipt chain, once
  the browser has it; before that the link names only the policy.
- **The ballot receipt** (the `BALLOT_RECEIPT` template) gets two variables.
  `tracking_id` is the ballot's full Tracking ID, in 13 groups (the stored
  Tracking ID v3, or the earlier ID when the ballot has none), which the
  default template prints in place of `ballot_id` when it is set. The PDF
  carries the full Tracking ID, the hubs' links and a QR code of the
  tracker's link, which holds no secret; it carries no receipt chain, voter
  signature or receipt key. `hubs` is a list of
  `{name, operator, url}` in a random order for each receipt, and is empty
  unless the event is transparent and `hub_updates.cast_email` is not `off`.
  Each `url` carries the Tracking ID as `watch-id`. Custom templates keep working
  without either variable.
- **The cast email.** When a `BALLOT_RECEIPT` report is sent by email (a
  report task with recipients, or a voter ID, sends it), the email's text gets
  a section below the template's own: the ballot's full Tracking ID and one
  link to each hub, in the receipt's random order, one to a line, in plain
  text. Like the PDF, it carries no receipt chain, voter signature or
  receipt key. An HTML body gets the same section before `</body>`. The switch is the
  receipt's: with no hubs (not transparent, `hub_updates.cast_email` `off`, or
  no hub with a site) the email is the template's text untouched. If the
  ballot can't be read again when the email goes, it goes without the section
  and the log says so. Step's own ballot-receipt task passes no recipients and
  no voter ID (the receipt route keeps the real voter ID out of the task), so
  it sends no email: a deployment that emails the receipt adds the recipients.

Each hub's `name` and `operator` come from the policy, and a hub whose site is
not a plain HTTP(S) address without credentials is left out. The admin portal
lists the hubs read-only under the switches, in the policy's order, and says
that voters see them in a random order.

### Deleting, exporting and importing events

- Deleting a transparent event freezes its logs first, with
  `POST /admin/logs/<name>/freeze`. The deletion fails if a freeze fails,
  unless the sidecar doesn't know the log.
- An event's export leaves the `vitrine` schema of its electoral-log database
  out. An imported event's transparency is disabled, since the logs belong to
  the event it was exported from.

## The deployment configuration

Harvest drafts each event's policy from the deployment configuration, a TOML
file that `HARVEST_VITRINE_CONFIG_FILE` names, and from the event. The
development environment's is
[`.devcontainer/vitrine/deployment.toml`](https://github.com/sequentech/step/blob/main/.devcontainer/vitrine/deployment.toml).
Harvest checks it whenever it reads it, against the rules of Vitrine's
`specs/policy.md`, section 3, that the configuration decides, so that every
draft made from it is valid. Unknown keys are errors.

Names (of authorities, auditors, witnesses, groups, monitors, hubs and parties)
are 1 to 64 bytes of `A-Z a-z 0-9 . _ -`, and not `none`. URLs are `https`,
or `http` on `localhost`, `127.0.0.1` or `[::1]`. Verifier keys are signed-note
vkeys of Vitrine format v2, all ML-DSA-44: note keys (type `T`) for
authorities, auditors and monitors, and `0x06` cosigner keys for witnesses,
hubs and hub witnesses. There are at most 16 witnesses, and at most 16 per hub.

### Top-level keys

| Key | Required | Meaning |
| --- | --- | --- |
| `domain` | Yes | The logs' origins are `<domain>/<tenant id>/<event id>/<log>`. Printable ASCII without `+`; it can't start with `vitrine/` or `cosignature/`. |
| `operator` | Yes | The party that runs the logs, as a name. |
| `quorum` | Yes | The app quorum: the name of a group or a witness. |
| `min_faults` | No | Every quorum must tolerate this many more faulty parties. |
| `platform` | No | The party whose software runs the deployment: the policy's `platform` line. Default `Sequent`. Its witnesses count as faulty, like the operator's, and a hub it runs is not independent. |
| `words` | No | Deprecated and ignored (a warning is logged): policies have no words now, their ID is shown in groups of four. A configuration that still has the key loads. |
| `mmd` | No | The maximum merge delay of promises, in seconds. Default 30, at most 3600. |
| `explorer_url` | No | The explorer's page for a policy, with `{policy_id}` where the ID goes. The Transparency tab links to it. |
| `monitor_quorum` | No | How many monitors, of distinct parties, must report an availability failure before verifiers show it as established. At least two and at most the number of monitors; at least two distinct monitor parties are required. |
| `explorers` | No | A list of URLs of other explorer pages that anyone can use to look a record up. The policy gets one `explorer <url>` line per entry. The portal shows them, with the monitors' and hubs' own explorers, under "Look it up elsewhere". |
| `browser_period` | No | How often hubs anchor in the browser layer, and app hubs in bootstrap hubs, in seconds. Vitrine's default is 600. |

### Sections

| Section | Keys | Meaning |
| --- | --- | --- |
| `[profiles]` | `election`, `events` | The meaning hashes of the reviewed `vitrine/election/ballots/v3` (`sha256:b2862934…`) and `vitrine/election/events/v1` (`sha256:a76f2043…`) profiles, each `sha256:` and 64 hex digits. A Vitrine image lists them in `/usr/local/share/vitrine-dev/meaning-hashes`. The `ballots` log always gets a `vrf` line. |
| `[sign]` | `threshold`, `authorities` | How many of the listed authorities must sign a policy. It must list the Board, which seals. |
| `[redaction]` | `threshold`, `authorities` | Optional: who approves redaction notices, in the same shape. Without it, nothing can be redacted. |
| `[anchor]` | `period`, `max_gap` | Optional: public logs that grew anchor in hubs every `period` seconds (at least 1); private logs send blinded anchors every period even when idle. Monitors report `anchor-late` when a checkpoint waited more than `max_gap` seconds for an anchor. Vitrine's default is 10 and 60. |
| `[anchor_hubs]` | `min`, `min_independent` | Optional stronger requirements. The election profiles always require a subset of at least two pairwise independent app hubs, at least one run by neither the operator nor the platform; bootstrap hubs do not count. The drafted policy says `anchor-hubs 2 1` at least, when the hubs allow it. |
| `[[authorities]]` | `name`, `vkey`, `role` | The policy's authorities. `role` is `board`, `operator` or `other`; exactly one is the Board and exactly one the operator, whose key signs the `events` statements. |
| `[[auditors]]` | `name`, `vkey` | The auditors who may read private logs. A private event needs one. |
| `[[witnesses]]` | `name`, `vkey`, `url`, `party` | The logs' witnesses. `url` is optional; `party` defaults to the witness's own name. |
| `[[groups]]` | `name`, `threshold`, `members` | Groups of witnesses and groups, for the quorum. `threshold` is a number, `any` or `all`. Members are defined before the group and belong to one group only. |
| `[[monitors]]` | `name`, `vkey`, `url`, `party`, `explorer` | The policy's monitors, which check the logs and collect evidence. `explorer` is optional: the URL of an explorer page the monitor publishes; the policy gets a `monitor-explorer <name> <url>` line. |
| `[[mirrors]]` | `url`, `party`, `logs` | Mirrors of the logs' tiles. `url` has `{path}` where the log's path on the sidecar goes; `party` defaults to the operator; `logs` (`ballots`, `events`) defaults to both. A public event needs a `ballots` mirror that the operator doesn't run. |
| `[[hubs]]` | `name`, `vkey`, `url`, `operator`, `explorer`, `ballot_verifier`, `role`, `witnesses`, `groups`, `quorum` | Anchor hubs for both public and private events. `explorer` is optional: the URL of an explorer page the hub publishes; the policy gets a `hub-explorer <name> <url>` line. `ballot_verifier` is optional: the base URL of the ballot verifier the hub runs, where a voter checks an audited ballot (https, or http on localhost); the policy gets a `hub-ballot-verifier <name> <url>` line. `role` is `app` (the default: the logs anchor in it) or `bootstrap` (it stands in for the browser layer). `witnesses` and `groups` have the shapes above. |

Harvest also checks that:

- no key appears twice anywhere in the configuration, and the logs' own keys
  are none of them;
- with the operator's witnesses counted as faulty, two inconsistent
  checkpoints can't both meet a quorum, and the quorum tolerates `min_faults`
  more faulty parties;
- with app hubs, the witnesses have distinct key names, and there are at most
  31 of them;
- a bootstrap hub isn't run by the operator or the platform and is independent of every app
  hub, and the app hubs meet `[anchor_hubs]` and the unconditional election-profile floor;
- the profile bindings equal the two reviewed built-in meaning hashes in the configuration. Unknown, obsolete or future meanings need an explicit integration update and are refused.

### What comes from the event

The draft takes its `name` (`<tenant slug>/<event id>`, or
`<tenant id>/<event id>` when the slug can't be a name), `visibility` (the
mode), `required on`, and for a private event a random `policy-salt`, from the
event. Private drafts also include a `blinded` line for each log: Harvest calls the authenticated, idempotent `POST /admin/logs/<name>/blinded-key` with the derived pseudo-origin. The sidecar generates and durably stores the secret keys; Step keeps only their public vkeys. Both modes retain the hubs and monitor requirements. Its `opens` is the earliest scheduled start of the event's elections and
`closes` the latest scheduled end, grace periods included: the policy can't be
drafted while an election has no scheduled start or end, its own or the
event's. Its `quiet` period is the last 3600 seconds before `closes`, or the
whole window if it is shorter. The `ballots` log's `param` lines name the event
and its elections. Each log's `log`, `vrf`, `mirror`, `mirror-party` and
`profile` lines come from the logs that the sidecar created and the
configuration. Everything else comes from the configuration.

Two lines follow the deployment, not the event. `platform` is the
configuration's `platform` (`Sequent` by default) and sits right after
`operator`. `anchor-hubs` is `2 1` when the configured hubs allow it, so that
at least one hub is run by neither the operator nor the platform; a stronger
`[anchor_hubs]` rule is kept, a weaker one is raised to it. A draft has no
`words` line. The `contact` lines come from the election event's
`presentation.authority_contact`, one line for each kind that is set, right
after `platform`, in the order `name`, `email`, `phone`, `url`. Each value
follows rule 19 of the policy specification: a name is 1 to 128 bytes of text
with single spaces and no line breaks, control or format characters; an email is
an ASCII `local@domain` address of at most 254 bytes; a phone is `+` and 7 to 15
digits, the first not `0`; a URL is an absolute `https` URL, so `http` is
refused even on localhost. Windmill reads the stored contact tolerantly and
leaves out a kind that is empty or breaks its syntax, with a warning in its
log, so that the draft the Board seals is always valid; `draft` itself refuses
a contact that breaks it. A draft without a contact has no `contact` lines. A
successor policy may change the contact even after voting opens, but the tab
locks the fields then. Until the policy carries a contact, voters see the
contact in the portal only as "From the election's settings", never as the
policy's.

### Problems that the hubs list

A hub lists the problems it has recorded for a policy at
`GET <hub>/problems?policy=sha256:<hex>`, which answers
`{hub, problems: [{id, kind, subject, policy, logged_at, entry}], more}`. Each
row points to an evidence file that anyone can check, and the hub's site opens
it at `<hub-explorer url>#policy=<sha256:hex>&problem=<evidence hex>`. The
voting portal's **Ballot status** dialog and the admin Transparency tab ask
every hub of the sealed policy once (two pages of 50 rows at most) and show a
notice when any of them lists a problem. Each app keeps the call in one small
module (`services/vitrine/hubProblems.ts` in the voting portal,
`services/HubProblems.ts` in the admin portal), because the SDK has no client
for it yet. The notice names each kind in plain words ("Two versions of the
record" for `split-view`, "A promised entry is missing" for `broken-promise`,
"An entry breaks the rules" for `bad-entry`, `hub-entry`, `time-regression` and
`bad-checkpoint`, "Two policies" for `policy-equivocation` and "Code that isn't
logged" for `unlogged-code`), never by its code, and any other kind as "A problem
recorded by a hub". It names the hubs that list the problem and links to the
proof on the hub's site, and it says that it is a convenience of the portal: it
works only while the portal tells the truth, and the hubs' emails, sites and the
extension work even if it does not. A hub that does not answer is never shown as
a problem, and availability reports (a log or hub that stopped answering) are
not hub evidence and are never read.

## Environment variables

Empty values count as unset. The compose files pass every one of them to the
services that read them.

### Harvest

| Variable | Default | Meaning |
| --- | --- | --- |
| `HARVEST_VITRINE_INTERNAL_URL` | Unset | The sidecar's internal listener, over HTTP/2 cleartext. Unset, transparent events' casts get `unavailable` and the Transparency tab can't create logs. |
| `HARVEST_VITRINE_ADMIN_TOKEN_FILE` | Unset | A file with the sidecar's admin token, for the Transparency tab. |
| `HARVEST_VITRINE_CONFIG_FILE` | Unset | The deployment configuration. Unset, no event can be made transparent. |
| `HARVEST_VITRINE_BUDGET_MS` | 800 | How long a cast waits for its receipt in all. |
| `HARVEST_VITRINE_WAIT_MS` | 600 | The `timeout` of the sidecar's `wait`, below the budget, so that the sidecar answers before Harvest gives up. |
| `HARVEST_VITRINE_BREAKER_FAILURES` | 5 | The failures in a row that open the circuit breaker. |
| `HARVEST_VITRINE_BREAKER_OPEN_SECS` | 30 | How long the breaker stays open. |
| `HARVEST_VITRINE_DEV_WITNESS_ADMINS` | Unset | Development only: see below. |

`HARVEST_VITRINE_DEV_WITNESS_ADMINS` is a comma-separated list of
`<witness internal URL>|<admin token file>` pairs. When it is set, Harvest
posts each log's enrolment note to those witnesses after a policy upload. In
production, leave it unset: the witnesses' operators post the notes.

### Windmill

| Variable | Meaning |
| --- | --- |
| `WINDMILL_VITRINE_INTERNAL_URL` | The sidecar's internal listener. |
| `WINDMILL_VITRINE_ADMIN_TOKEN_FILE` | A file with the sidecar's admin token, to freeze an event's logs before deleting it. |
| `WINDMILL_VITRINE_AUTHORITY_KEY_FILE` | The operator's `authority` key, which signs the `events` statements, in the `PRIVATE+KEY+<name>+<key ID>+<key>` format of `golang.org/x/mod/sumdb/note`. Its vkey must be the policy's `operator` authority. |
| `WINDMILL_VITRINE_PORTAL_VERSION` | The voting portal's version, for the config statements' `release` line. The compose files set it from `APP_VERSION`. |
| `VITRINE_VRF_KEY_FILE` | Development and previews only: a file with the `ballots` log's VRF secret key in hex (`vitrine-log keygen-vrf` writes one), used instead of the vault's `boards/{board}/vrf`. Honoured only with `VITRINE_DEV_PREVIEW=1`; set without it, every VRF key read fails. |

Windmill beat's `--vitrine-statements-interval` (default 15) is the time, in
seconds, between its scans for statements to log.

### Electoral log

| Variable | Meaning |
| --- | --- |
| `ELECTORAL_LOG_PG_VITRINE_USER` | The sidecar's role. Windmill lets it connect to and create schemas in each event database it creates. Unset, event databases get no Vitrine grants. |
| `ELECTORAL_LOG_PG_VITRINE_PASSWORD` | Its password. The database's initialization sets it, and `vitrine-setup` writes it into the sidecar's configuration. |
| `ELECTORAL_LOG_PG_VITRINE_DATABASE` | The sidecar's own database, with the registry of its logs. |
| `ELECTORAL_LOG_PG_VITRINE_QUEUE_ROLE` | The role that the sidecar grants a `ballots` log's queue to. The application role and the sidecar's role are members of it. |

`.devcontainer/postgresql/init-electoral-log.sh` creates both roles and the
sidecar's database. An event database created before the sidecar's role
existed gets its grants from `electoral-log-admin upgrade-event-databases`.

## Running in development

The sidecar and two witnesses run under the opt-in compose profile `vitrine`.
The profile supplies the sidecar and log witnesses only. Before enabling an event, separately run the two app hubs, their witnesses, and two monitors named in `.devcontainer/vitrine/deployment.toml`, or replace their URLs, verifier keys and party labels with an explicitly provisioned infrastructure configuration using `HARVEST_VITRINE_CONFIG_FILE`. The checked-in development key files describe those identities; they do not start these additional services. The full Vitrine `deploy/` stack is an example of the required lifecycle, but its keys must be copied from its actual configuration rather than assumed to match this file.

The hub operators must authorize the sidecar's enrolment signer, and the monitor operators must load each event's sealed policy into their monitor configurations before monitoring that event; an answering listener alone does not establish that it watches the event. Until that infrastructure is running, do not enable a production-like transparent event or claim complete verification. Missing hub or monitor responses remain pending or unavailable; the application never lowers profile requirements to make a local stack pass. Without the compose profile, the URLs above don't answer: transparent events' casts get an
`unavailable` receipt, and the Transparency tab can't create logs.

1. Build the image from a Vitrine checkout. It has every Vitrine binary,
   including the `vitrine` CLI:

   ```bash
   cd vitrine
   docker build -f deploy/Dockerfile --target runtime -t vitrine-log:dev .
   ```

   The meaning hashes in `.devcontainer/vitrine/deployment.toml` must be the
   image's:

   ```bash
   docker run --rm vitrine-log:dev cat /usr/local/share/vitrine-dev/meaning-hashes
   ```

2. Start the services with the base stack:

   ```bash
   docker compose --profile base --profile vitrine up -d
   ```

   `vitrine-setup` copies the development keys and tokens of
   `.devcontainer/vitrine/secrets/` into a volume, readable by the services'
   user only, and writes the services' configuration files. The services share
   the network namespace of the `vitrine` service:

   | Port | Service |
   | --- | --- |
   | `8094` | The sidecar's public listener, also on the host at `http://localhost:8094` |
   | `8095` | The sidecar's internal listener: `http://vitrine:8095` for Harvest and Windmill |
   | `8096`, `8097` | Witness 1: public listener and admin listener |
   | `8098`, `8099` | Witness 2: public listener and admin listener |

   The development sidecar runs with `--dev-no-standby`, since its PostgreSQL
   has no synchronous standby.

3. The sidecar's configuration lists the election event databases that exist
   when `vitrine-setup` runs. After creating an election event, and before
   enabling its transparency, run the setup again and restart the sidecar:

   ```bash
   docker compose --profile base --profile vitrine up -d --force-recreate vitrine-setup vitrine-log
   ```

4. In the admin portal, open the event's Transparency tab, enable
   transparency, and copy the draft policy to a file, for example
   `draft.txt`. Seal it as the development Board, whose key is in
   `.devcontainer/vitrine/secrets/board.key`, with the image's CLI:

   ```bash
   docker run --rm --network none --user "$(id -u):$(id -g)" \
     -v "$PWD:/work" -w /work vitrine-log:dev \
     vitrine policy seal draft.txt \
       --key .devcontainer/vitrine/secrets/board.key --authority board \
       --out policy.txt
   ```

   The development `[sign]` asks for the Board's signature only, which
   sealing adds. The `vitrine policy check policy.txt` checks the result; `vitrine policy id policy.txt` prints the policy's ID, in groups of four, for the Board to announce. Upload
   `policy.txt` in the Transparency tab. Harvest installs it in both logs and,
   with `HARVEST_VITRINE_DEV_WITNESS_ADMINS`, enrols the logs in both
   witnesses.

The keys and tokens in `.devcontainer/vitrine/secrets/` are for development
only. In production, the Board keeps its key offline, the operator's key is in
the deployment's secrets, and every token is the deployment's own.

## Tests

From `packages/`:

- **Entries and statements.** `cargo test -p electoral-log --test
  vitrine_vectors` checks step's encoders against Vitrine's vectors, copied in
  `packages/electoral-log/tests/vitrine-vectors/` from Vitrine's
  `profiles/election/ballots/v3/vectors`, `profiles/election/events/v1/vectors` and
  `testdata/styles`. Copy them again when Vitrine's profiles change.
- **The ballot box and its queue.** The `ACCEPT_WITH_VITRINE` contract
  tests, idempotent casting included, are in
  `packages/electoral-log/tests/ballot_box.rs`. They create a minimal copy of
  the sidecar's queue table, and run with the electoral-log PostgreSQL suite
  against a disposable PostgreSQL, as the
  [electoral log's tests](./13-electoral-log/01-electoral-log-design.md#15-testing)
  do: `cargo test -p electoral-log --test ballot_box -- --ignored
  --test-threads=1` with the `ELECTORAL_LOG_TEST_DATABASE_URL` and
  `ELECTORAL_LOG_PG_*` variables of that suite. `--test vitrine_grants`
  checks the sidecar role's grants in the event databases that Windmill
  creates.
- **Harvest's receipt at cast.** `cargo test -p harvest services::vitrine`
  runs the fail-safe tests against local stand-ins of the sidecar: stopped,
  slower than the budget, and answering garbage, each cast gets
  `unavailable`, and the breaker opens and closes.
- **Windmill.** `cargo test -p windmill --lib services::vitrine` covers the
  configuration, the policy draft and its refusals, the statements and their
  hashes, and the own-ballot check of voters' forwards.
- **Against a running sidecar.** `windmill/tests/vitrine_sidecar.rs` creates
  an event's logs, installs a sealed policy, enrols the logs in the witnesses,
  casts a ballot through the ballot box's queue, checks a voter's forward of
  its receipt, and logs and receipts the config and `voting-opened`
  statements. It needs the sidecar and the witnesses, and an event database
  that the sidecar's configuration lists. In the dev container:

  ```bash
  S=/workspaces/step/.devcontainer/vitrine/secrets
  WINDMILL_VITRINE_TEST_INTERNAL_URL=http://vitrine:8095 \
  WINDMILL_VITRINE_TEST_ADMIN_TOKEN_FILE=$S/admin.token \
  WINDMILL_VITRINE_TEST_DATABASE_URL=postgres://electoral_log:electoral_log@postgres:5432/<event database> \
  ELECTORAL_LOG_PG_VITRINE_QUEUE_ROLE=vitrine_queue \
  WINDMILL_VITRINE_TEST_WITNESS_ADMINS="http://vitrine:8097|$S/witness-1.token,http://vitrine:8099|$S/witness-2.token" \
  cargo test -p windmill --test vitrine_sidecar -- --ignored
  ```

### Native queue and production verifier rehearsal

For an isolated contract run, start Vitrine's `vitrine-testkit` example
`integration_server` with a **new** absolute capability-file path. It creates
its own `vitrine-testkit-*` PostgreSQL container, native log, witnesses, hubs,
bootstrap hub and monitor listeners. Keep that process running while the
checks run; stop it with SIGTERM or Ctrl-C to shut down its services and
remove its own container. The owner-only capability file contains test
credentials: never commit or publish it.

Build `windmill`'s `vitrine_sidecar` test with `--no-run`, then use the exact
executable path printed by Cargo:

```sh
cargo test --offline --manifest-path packages/Cargo.toml \
  -p windmill --test vitrine_sidecar --no-run
python3 scripts/vitrine-live-contract.py \
  /absolute/fresh-capabilities.json /absolute/vitrine_sidecar-TEST_HASH \
  /absolute/new-run-directory
```

The helper accepts only an explicitly supplied local development simulation,
retains Step's Board/operator authority pins, and builds its deployment file
from the running services' actual public keys and URLs. It runs both public
and private contracts, refuses an existing output directory and keeps
credentials out of its output. The public case exports the exact queued
entry's original issued receipt, a witnessed record, the signed policy,
acknowledgement and config/opened statement chains. The private case exports
no private policy or read secret.

After building the ballot verifier and installing its Playwright Chromium,
run its production receipt page against that public output:

```sh
node scripts/vitrine-browser.mjs packages/ballot-verifier/dist \
  /absolute/new-run-directory/public /absolute/browser-results
```

The browser runner checks a pasted chain and an uploaded receipt file at
1280 and 390 pixels, compares the offered policy ID with the fixture's
independently supplied ID before pinning, verifies the voter's own ballot,
rejects another ballot ID and a modified signed policy, and records
screenshots plus proof results. It checks full-page overflow, runs axe over
the receipt result, and refuses cookies, authorization or referrers on public
proof requests. `STEP_VITRINE_PLAYWRIGHT_MODULE` can select a matching pinned
Playwright installation in a browser container; the validated container uses
Playwright 1.64.1. Every browser process and its temporary static listener
shuts down when the script ends. Set `STEP_VITRINE_RECORD_VIDEO=1` to retain
actual browser clips for the public workflow.

The final package source also supplies deterministic full receipt-chain
regressions for WAICT signature normalization. To compare the installed Step
browser SDK with the compiled native verifier, build `@vitrine/verify-wasm`
in a Vitrine checkout whose production source matches the recorded
`packages/vendor-npm/VITRINE_COMMIT`, then run:

```sh
node scripts/vitrine-conformance-browser.mjs /absolute/vitrine-checkout \
  /absolute/new-conformance-results
```

This runner reads the ten shared chains from that exact Git revision, checks
the installed SDK in Node and actual Chromium, and writes a screenshot plus
the two backends' verdicts and WASM digest. Valid quorums survive extra bad
known-witness lines, including malformed-length/time payloads; insufficient
distinct valid signatures are refused. It makes no live-service request.
`STEP_VITRINE_PLAYWRIGHT_MODULE` selects a matching installed runner when
using the pinned browser container. Its static listener and browser shut
down on completion.

This rehearsal uses synthetic accepted ballot rows and real native
cryptographic receipts. It exercises the transactional queue and production
independent-verifier page; it does not deploy the authenticated Step,
Hasura/Harvest or Keycloak stack, or perform a complete encrypted voting
ceremony. The voting/admin component suites and type checks cover those
frontend contracts separately. Local party labels do not establish
organizational independence, and an answering monitor listener does not
establish that it subscribed to the newly created event.
