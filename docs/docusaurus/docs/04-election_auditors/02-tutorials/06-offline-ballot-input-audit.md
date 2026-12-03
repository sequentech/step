---
id: offline-ballot-input-audit
title: Offline Ballot Input Audit
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

This workflow links signed electoral-log cast-vote statements to stored ballot
contents and the exact B3 pre-shuffle input multiset for one tally/area/contest.
It operates on copied evidence, without live Windmill, Hasura, or Keycloak APIs.

The four core commands have different boundaries:

1. `export-ballot-audit` reads restored local Hasura, Keycloak, and B3 PostgreSQL
   databases, plus copied B3 blob files when needed.
2. `export-electoral-log` reads a loopback ImmuDB service restored from a copy.
3. `prepare-ballot-audit` selects and validates inputs from pinned local exports.
4. `ballot-audit` checks the complete prepared scope using local files only.

Optionally, `audit-cast-history` compares event/election-wide Hasura history
across **all areas** with signed cast-vote logs. This is a separate coverage
layer, not an inference from the area-scoped selected set.

Acquisition, input reconciliation, and universal cryptographic verification
are separate. A passing input audit is not a complete election audit.

## Scope and exit statuses

| In scope | Out of scope |
| --- | --- |
| Signed cast-vote statements, stored ballot content, selection from a frozen eligibility decision, and the exact B3 pre-shuffle `Ballots` multiset for one tally/area/contest | Velvet final counting |
| Signature checks on the electoral-log messages supplied | ImmuDB inclusion and consistency proofs |
| Positions before the shuffle | Any link from a voter to a decrypted plaintext |

### Build the binaries

From `packages/`:

```sh
cargo build --release -p ballot-audit --bins
```

This produces `ballot-audit`, `prepare-ballot-audit`, `audit-cast-history`,
`export-ballot-audit`, `export-electoral-log`, and `audit-tally`. Build the
Braid verifier with `cargo build --release -p braid --bin verify`.

### Exit statuses

All six commands share these statuses:

| Status | Meaning |
| --- | --- |
| `0` | Success. |
| `1` | Verification failed or the evidence contradicts itself or the pinned scope (digest, signature, hash, or multiset mismatch). This includes a signed cast-vote record whose ballot no stored row holds, in `audit-cast-history` and `prepare-ballot-audit`, and a later signed revote that `prepare-ballot-audit` did not select. Also the default for unclassified errors, and for duplicate selected receipts in `prepare-ballot-audit` and `ballot-audit`. |
| `2` | Command-line usage error, reported by clap. Nothing else uses it. |
| `3` | Incomplete evidence: a missing batch, or a looked-up receipt that is not selected. Neither consistency nor contradiction is established. `ballot-audit` and `audit-cast-history` still print their JSON report. |
| `4` | Invalid or unsupported input, or an acquisition failure (unreadable or malformed file, malformed pin, unsupported ceremony, refused connection, existing output directory). |

Wrappers must not treat `2` as anything but a usage error, and must not collapse
`3` into success or into `1`: an incomplete result is not a passing audit.

## Audit a whole tally with `audit-tally`

`audit-tally` runs the commands below for every area and contest of one tally.
It needs only the trusted inputs from the election authority:

```sh
audit-tally --connections connections.json \
  --tally-session-id "$TALLY_SESSION_ID" \
  --public-key-sha512 "$PUBLIC_KEY_SHA512" \
  --electoral-log-system-public-key "$ELECTORAL_LOG_SYSTEM_PUBLIC_KEY" \
  --immudb-server-url http://127.0.0.1:43322 --immudb-username "$IMMUDB_READ_ONLY_USER" \
  --b3-server-url http://127.0.0.1:50051 \
  --output audit
```

1. In one read-only Hasura snapshot it reads the tally session, its contest
   rows and the event board, and writes one `scopes/NNN/scope.json` per row.
   It derives the policy, the contest and the batches with the rules that
   `export-ballot-audit` uses to check a scope. The export still checks each
   derived scope against the saved tally.
2. It runs `export-electoral-log` once for the event, then
   `export-ballot-audit`, `prepare-ballot-audit` and `ballot-audit` for each
   scope, and `audit-cast-history` once per election. It passes the digests of
   the files it has just written as the pins.
3. It runs the Braid `verify` program once for the board. `--batches` is the
   union of the tally's batches and every batch with `Ballots` statements in the
   B3 copy, so Braid fails if a batch of this tally is not verified.

`--electoral-log-export <dir>` uses an existing `export-electoral-log`
directory instead of ImmuDB. Without `--b3-server-url`, Braid does not run and
the result is incomplete. `--braid-verify <path>` selects the verifier; the
default is `verify` next to `audit-tally`.

The output directory holds `tally-plan.json`, the per-scope directories,
`history/<election ID>.json`, `braid/verify.log`, `audit-record.json` and
`public-summary.json`. The audit record lists each command line, exit code,
status and output digest. The public summary has counts and statuses only: no
voter IDs, receipts or batch positions. The console shows each step with its
command, exit code, messages and output digests, followed by the content of
its files and a results section; keys that hold voter IDs, ballot contents or
Keycloak users are left out. The exit status is the most serious
step status: `1` before `4` before `3`. A step that did not run counts as `3`,
and a usage error (`2`) of a child command counts as `4`.

The pins inside one run only protect files from changes between its steps.
The trust anchors stay outside the copies: the tally ID, the two keys and the
digests of the backups. Each command below can still run on its own to repeat
or examine one step.

## Run the audit with the audit image

`packages/ballot-audit/Dockerfile.prod` builds one image that restores the
backups into copies inside the container and runs `audit-tally` on them. Build
it from `packages/`:

```sh
docker build -f ballot-audit/Dockerfile.prod -t ballot-audit:<commit> .
```

The image is based on `postgres:18-bookworm` and holds the six ballot audit
commands, the B3 server (`b3-server`), the Braid `verify` program and ImmuDB
1.9.6 (`immudb`, `immuadmin`, `immuclient`, pinned by SHA-256). Put the backups
in one directory: `hasura.dump`, `keycloak.dump` and `b3.dump` (`pg_dump`
custom format), one `immuadmin hot-backup` file per ImmuDB database (`<database>.bkp` or
`<database>_backup_<YYYYMMDD>_<HHMMSS>.bkp`), `b3-blobs.tar.gz` for file-backed
boards, and `backup-digests.txt` with the digests from the
system operator in `sha512sum` format. Then:

```sh
docker run --rm --network none -v <backups>:/backups:ro -v <empty output>:/output \
  ballot-audit:<commit> --tally-session-id "$TALLY_SESSION_ID" \
  --public-key-sha512 "$PUBLIC_KEY_SHA512" \
  --electoral-log-system-public-key "$ELECTORAL_LOG_SYSTEM_PUBLIC_KEY"
```

For a tally of a non-default keys ceremony, add
`--environment-slug "$ENVIRONMENT_SLUG"` with the authenticated deployment
slug.

The entry point (`image/run-audit`) refuses a backup whose digest differs or is
missing, and an output directory that is not empty. It restores the PostgreSQL
backups into one PostgreSQL 18 server with `pg_restore --no-owner
--no-privileges` and makes the role `ballot_audit_reader` with
`pg_read_all_data`. It starts an empty ImmuDB with a new admin password,
restores each hot backup into a database of the same name with
`immuadmin hot-restore` and stops if one does not restore, then gives `ballot_audit_reader` read access to each ImmuDB
database. It starts the B3 server on the B3 copy, writes `connections.json` and
runs `audit-tally`. With `--network none` the container has only `127.0.0.1`,
which the loopback-only rules of the tools accept. The container shows the
restore logs and the console output of `audit-tally`, and keeps only a copy of
that output in `<output>/audit-output.log` and its digest in
`<output>/audit-output.log.sha512`, owned by the owner of
`backup-digests.txt`. The passwords of the copies are redacted from the logs.
The files of `audit-tally` stay in the container. The exit status is
the exit status of `audit-tally`. The copies are removed with the container.

`shell` in place of the options restores the copies and opens a shell in
`/output`, with read-only `psql` access to the copies, to run one command at a
time.

## Existing checks and the gap addressed

The reviewed `release/10.0` baseline, source commit
`d6d05a1cbaf9cc967c329005fa852fca10152a4e`, already has:

- Auditable-ballot re-encryption checks using uploaded plaintext/randomness.
  They check the uploaded ballot against itself, not against tally inputs.
- Receipt lookup in stored cast-vote rows, without tally membership verification.
- Windmill batch reconciliation during extraction: weighted divergence aborts,
  nonweighted divergence warns and keeps the posted batch, and completed batch
  extraction can be skipped. This is not an independent completed-tally audit.
- Braid universal verification of protocol signatures, configuration, mixing,
  and decryption. It does not reproduce receipt hashing or voter/revote/census
  selection. Its existing CLI uses a gRPC server, and its
  [`--ballot-hash` argument is unimplemented](https://github.com/sequentech/step/blob/d6d05a1cbaf9cc967c329005fa852fca10152a4e/packages/braid/src/bin/verify.rs#L29-L33).

The pinned source links in this page all point at that commit:

| Topic | Source |
| --- | --- |
| Braid `--ballot-hash` unimplemented | `packages/braid/src/bin/verify.rs#L29-L33` |
| Native board mapping | `packages/windmill/src/services/ceremonies/keys_ceremony.rs#L39-L74` |
| B3 blob storage | `packages/b3/src/grpc/server.rs#L189-L218` |
| Receipt hashing | `packages/sequent-core/src/encrypt.rs#L545-L571` |
| `Message::verify` artifact hook | `packages/b3/src/messages/message.rs#L399-L418` |
| Latest-valid selection | `packages/windmill/src/services/cast_votes.rs#L103-L159` |
| Eligibility and multiplicity | `packages/windmill/src/services/users.rs#L349-L437` |
| Auditable-ballots archive format | `packages/windmill/src/services/ceremonies/auditable_ballots.rs#L20-L74` |

The new commands connect signed electoral-log evidence, original cast-vote
content, complete scoped selection, and signed B3 input artifacts. They do not
replace re-encryption checks, immudb history proofs, mix/decryption proofs, or
final counting verification.

## Prerequisites: frozen evidence and independent trust

Preserve the original backups unchanged. Restore disposable working copies
into isolated local databases, prevent application writers from connecting,
and use read-only accounts. A read-only transaction does not mean the database
process never writes logs or other runtime files.

Establish a consistent historical boundary across Hasura, B3, immudb, and the
eligibility evidence. Independent database transactions do not create a common
cross-database snapshot, and independent database snapshots do not prove
cross-system historical consistency. Records that match across the snapshots
are not a claim that they were consistent at any historical moment. B3 blob files must also match the copied SQL state.
Record and authenticate backup identities, checkpoint references, scope, and
exact-byte SHA-512 source digests independently of the files under audit.

The three Hasura/B3/immudb copies alone may not recover historical enabled-user
state, area/election authorization, delegation, or weights. A corresponding
frozen Keycloak copy or independently preserved complete eligibility projection
may be necessary. Do not substitute current voter state or require live APIs.
If that evidence is unavailable, report the missing selection provenance.

Signed electoral-log messages do **not** prove membership in an immudb snapshot,
append-only consistency, archive completeness, or authenticated absence.
Transaction-inclusion and consistency proofs against trusted historical
checkpoints remain separate prerequisites; these commands do not verify them.

A newly calculated checksum only describes the bytes currently supplied.
Building a fresh manifest after alteration cannot prove the original historical
contents or selection. Generated acquisition/bundle hashes must retain a chain
to independently authenticated sources; they do not manufacture that trust.

### What the pins protect

A regenerated bundle with a regenerated `anchors.json` passes the audit: the
anchors only restate the bundle's own digests. The protection comes from
pins obtained outside the bundle:

| Pin | Must come from outside the bundle |
| --- | --- |
| Manifest and configuration SHA-512 given to `ballot-audit` | Yes |
| `electoral_log_system_public_key` in the scope | Yes. The manifest carries the system key, so anyone who can regenerate both the bundle and its pins can substitute keys. |
| The six source SHA-512 pins given to `prepare-ballot-audit` | Yes |

Do not feed `anchors.json` back to `ballot-audit` as the pins for evidence it
describes. The self-check that `prepare-ballot-audit` runs on its own output is
not independent evidence.

### Save and pin the exact scope

Create `scope.json` with `format_version: 1`, a `scope` object, and `batches`.
There is no selected-row list in this preparation input. The scope fields are:

- `tenant_id`, `election_event_id`, `election_id`, `area_id`, `tally_session_id`,
  `tally_session_contest_id`, and `board_name`.
- UUID fields must use canonical lowercase spelling, and `scope.json` rejects
  unknown fields.
- `contest_id`: the named contest for single-contest encryption, or JSON `null`
  for the consolidated multiple-contest ciphertext.
- `base_batch`: numeric `TallySessionContest.session_id`, not the string tally
  session ID; `policy`: `unweighted`, `delegated`, or `weighted`. A tally that
  combines weighted and delegated voting is unsupported (`4`).
- `public_key_sha512`: the full lowercase hexadecimal B3 public-key artifact
  hash expected in the `Ballots` statements.
- `electoral_log_system_public_key`: the independently authenticated system
  public key in DER/SPKI, standard-base64 encoded with padding where required.

`batches` is the exact complete batch list, recovered from the saved mapping
and weighted `annotations.weight_bit_mask`, not a guessed numeric neighborhood.
Pin the exact `scope.json` bytes with a full SHA-512 digest, 128 lowercase hex
characters. Whitespace changes its digest. Batch `0` is a valid base batch: it
is the first contest-area of an event's first tally.

B3 `Ballots` statements carry configuration hashes and numeric batch IDs, not
tenant/area/tally labels. The authenticated saved mapping supplies that
application-level binding; a matching ciphertext alone cannot establish it.

For the default keys ceremony, the actual event board is
`election_event.bulletin_board_reference.database_name`. Non-default ceremonies
can use an election-specific board and deployment slug. Never invent an
area-specific board name or assume the event board always applies.
[Native board mapping](https://github.com/sequentech/step/blob/d6d05a1cbaf9cc967c329005fa852fca10152a4e/packages/windmill/src/services/ceremonies/keys_ceremony.rs#L39-L74).

## 1. Export the restored PostgreSQL evidence

`export-ballot-audit` connects directly to local PostgreSQL, not to application
APIs. A non-default keys ceremony needs `--environment-slug` with the
independently authenticated deployment slug: the exporter checks it against the
saved event board, requires exactly one event election for the ceremony and
derives that election's B3 board. Without the slug it fails closed. Do not
alter the saved ceremony data to make the exporter accept it.

Prepare a private `connections.json` using the actual restored databases and
backup identifiers. This example assumes local authentication is already
configured:

```json
{
  "format_version": 1,
  "hasura": {
    "connection_string": "host=127.0.0.1 port=55432 dbname=hasura_copy user=audit_reader",
    "restore_reference": "authenticated Hasura backup identifier"
  },
  "keycloak": {
    "connection_string": "host=127.0.0.1 port=55432 dbname=keycloak_copy user=audit_reader",
    "restore_reference": "authenticated historical Keycloak backup identifier"
  },
  "b3": {
    "connection_string": "host=127.0.0.1 port=55432 dbname=b3_copy user=audit_reader",
    "restore_reference": "authenticated B3 backup identifier"
  }
}
```

A connection may instead use an absolute Unix socket directory as `host`.
Each connection must name an explicit `dbname` and `user`, and may set at most
one port. If credentials are needed in connection strings, keep them in this private
local file, not command arguments, shared output, or a published audit.
The PostgreSQL exporter currently requires a Unix platform for these private
file-permission checks. The file must be regular, not a symlink, and have no
group/other permissions:

```sh
chmod 600 ./connections.json
export-ballot-audit \
  --scope ./scope.json --scope-sha512 "$SCOPE_SHA512" \
  --connections ./connections.json \
  --output ./postgres-export
```

The output directory must not exist and its parent must exist. Add
`--b3-blob-root /absolute/path/to/copied/blob-root` when needed.
`--statement-timeout-seconds` sets the per-statement PostgreSQL timeout for
every snapshot query (default `120`, minimum `1`). B3 can store
message bytes outside SQL; a database-only copy can then be insufficient.
[Native B3 blob storage](https://github.com/sequentech/step/blob/d6d05a1cbaf9cc967c329005fa852fca10152a4e/packages/b3/src/grpc/server.rs#L189-L218).

The exporter:

- Allows one literal loopback IP or absolute Unix socket host per connection.
  It rejects remote/DNS hosts, `hostaddr` overrides, custom startup options,
  multiple ports, and `sslmode=require`. `sslmode=prefer` is downgraded to
  `disable`, which is acceptable only because the host is loopback. Do not
  tunnel production through loopback.
- Uses a separate read-only, repeatable-read transaction for each database.
  It checks the saved event/election/session/ceremony/contest, policies, base
  batch, and weighted mapping against the pinned scope.
- Reads **all cast-vote history in the pinned tenant/event/election/area**,
  including every status and revote. It preserves original content strings.
  In the same Hasura transaction, it also captures event/election-wide history
  without an area filter for the optional historical-coverage check.
- Reproduces the frozen native eligibility predicate and records source
  attributes and reasons, rather than deriving eligibility from B3 membership.
  The Keycloak export is limited to the scope realm and area. Usernames are
  exported only under the `delegated` policy, where matching needs them.
  Delegators in other realms are counted, per delegate, in
  `cross_realm_delegation_counts` and summarised in `delegation_diagnostics`
  in `eligibility-reasons.json`; they are not exported by id. The
  `area_not_matched` reason no longer exists.
- Exports only the board's `Configuration`, `PublicKey`, and `PublicKeySigned`
  messages plus the scope's `Ballots` batches, not the whole board. It recovers
  missing message bytes from copied blobs, rejects database/blob disagreements,
  and checks decoded message fields against row index columns. Signature and
  inclusion checks happen later.

Valid ASCII board identifiers longer than 63 bytes retain their full names for
index/blob lookup; SQL relation lookup follows PostgreSQL's native lowercase
and 63-byte truncation, rejecting indexed name collisions. The best-effort
`index.message_count` is preserved beside the observed, exported (`board_index_count.exported`)
and mismatch counts, not treated as omission evidence or a fatal integrity check.

The new private output directory contains:

- `scope.json`, `cast-votes.json`, `eligible-voters.json`, `board-messages.json`.
- `cast-vote-history.json`, covering all areas/statuses/revotes in the pinned
  tenant/event/election, for the optional history command.
- `saved-mapping.json`, `keycloak-source.json`, `eligibility-reasons.json`,
  `board-source.json`, for examining provenance and upstream decisions.
- `acquisition.json`, recording file checksums, counts, per-database snapshots,
  operator-supplied restore references, and limitations.

Restore references are claims, not cryptographic proof. Authenticate the
acquisition record independently and retain historical source anchors before
using its hashes. This command neither acquires immudb data nor establishes a
cross-database/filesystem atomic snapshot. It requires all three restored
PostgreSQL databases; if the historical Keycloak copy is absent, use separately
authenticated exports and a complete frozen eligibility projection with step 3.

## 2. Export the locally restored ImmuDB records

Restore the copied database into an isolated local ImmuDB process using the
appropriate version/restore procedure. Keep original backups untouched and
prevent new election writes. `export-electoral-log` does not restore/start the
server, change its configuration, or read raw immudb storage files.

Set `ELECTORAL_LOG_DB` to the verified local database and
`IMMUDB_READ_ONLY_USER` to an existing read-only account. This example assumes
the disposable service listens on port `43322`; use its actual local port:

```sh
(
  read -r -s -p 'Local read-only ImmuDB password: ' BALLOT_AUDIT_IMMUDB_PASSWORD
  printf '\n'
  export BALLOT_AUDIT_IMMUDB_PASSWORD
  export-electoral-log \
    --server-url http://127.0.0.1:43322 \
    --database "$ELECTORAL_LOG_DB" \
    --username "$IMMUDB_READ_ONLY_USER" \
    --election-event-id "$ELECTION_EVENT_ID" \
    --election-id "$ELECTION_ID" \
    --output ./immudb-export
)
```

The default password environment variable is `BALLOT_AUDIT_IMMUDB_PASSWORD`;
`--password-env` accepts another variable's name, not a password. Only literal
loopback HTTP endpoints with a nonzero port are accepted, including IPv6
`http://[::1]:43322`. DNS names, remote addresses, embedded credentials, and URL
paths are rejected. Do not proxy production through this boundary.

`--election-event-id` is required. `--election-id` is optional: with it, only
that election's `CastVote` messages are exported; omit it for the event-wide
log that `audit-cast-history` needs. Both must be canonical lowercase UUIDs.

The exporter opens a session and a `ReadOnly` transaction, reads `CastVote`
`electoral_log_messages.message` BLOBs in ascending ID pages of 500, then rolls
back the read transaction and closes the session. It rejects non-increasing
IDs and missing, empty, or non-BLOB message values. Messages for other events
are excluded and counted.

It creates `electoral-log.json`, an unpadded-base64 array of original message
bytes, and `electoral-log-provenance.json`, with counts, a checksum, the
`filter` applied, `other_event_messages_excluded`, and limits. Rows are selected
by the unsigned `statement_kind` and `election_id` columns, so a row whose column
metadata was altered is not exported; the signed statement is checked against
the election filter, not the column.
This is **raw-record acquisition**, not signature verification. Signatures are
checked during preparation/audit. The generated checksum is not a historical
anchor or an immudb inclusion/consistency proof. The local snapshot is not
automatically synchronized with PostgreSQL or eligibility snapshots.

## 3. Prepare the complete selected bundle

`prepare-ballot-audit` reads six local files and requires a separately
supplied, independently authenticated 128-character lowercase SHA-512 pin for
each. It makes no database/network connections:

- Scope: the `format_version`, `scope`, and `batches` envelope described above.
- Cast votes: complete scoped history, including all statuses/revotes, or a
  full table export. Required fields: `id`, `tenant_id`, `election_event_id`,
  `election_id`, `area_id`, `created_at`, `voter_id_string`, `content`,
  `ballot_id`, `status`, `annotations`. Extra columns are ignored; required
  nullable columns must remain present. IDs must be unique valid UUIDs; scoped
  timestamps are RFC3339 or null. Status is `valid`, `discarded`, or `in-progress`.
- Frozen eligibility: `{format_version: 1, scope_sha512, voters}`. The digest
  binds the exact saved scope file; `voters` is the complete array of unique
  `{voter_id, multiplicity}` entries from the historical eligibility decision.
- Full B3 board: an unpadded-base64 array of original serialized B3 `Message`
  bytes, containing exactly one configuration message plus other protocol data.
- Full electoral log: an unpadded-base64 array of original Borsh-serialized
  `electoral_log::Message` bytes, not a hand-picked subset or JSON display export.
- Cast-vote history: the all-area history described in
  [reconcile all-area cast history](#optional-reconcile-all-area-cast-history-with-signed-logs),
  validated the same way.

After authenticating acquisition provenance and the six source pins:

```sh
prepare-ballot-audit \
  --scope ./postgres-export/scope.json --scope-sha512 "$SCOPE_SHA512" \
  --cast-votes ./postgres-export/cast-votes.json --cast-votes-sha512 "$CAST_VOTES_SHA512" \
  --eligible-voters ./postgres-export/eligible-voters.json \
  --eligible-voters-sha512 "$ELIGIBLE_VOTERS_SHA512" \
  --board-messages ./postgres-export/board-messages.json \
  --board-messages-sha512 "$BOARD_MESSAGES_SHA512" \
  --electoral-log ./immudb-export/electoral-log.json \
  --electoral-log-sha512 "$ELECTORAL_LOG_SHA512" \
  --saved-mapping ./postgres-export/saved-mapping.json \
  --saved-mapping-sha512 "$SAVED_MAPPING_SHA512" \
  --cast-vote-history ./postgres-export/cast-vote-history.json \
  --cast-vote-history-sha512 "$CAST_VOTE_HISTORY_SHA512" \
  --output ./prepared-audit
```

`--cast-vote-history` and `--cast-vote-history-sha512` are required unless
`--without-cast-vote-history` is given. Windmill posts the signed success log
only after the cast vote row commits, so every signed ballot of a selected voter
must still be held by a stored row. Selection orders revotes by the unsigned
`created_at`, so the signed log's timestamp is checked too. Preparation exits
`1` when:

- a selected voter has a signed cast-vote record whose ballot no stored row
  holds: the row was removed or its content replaced, including a later revote
  removed so that an earlier ballot is selected;
- a selected voter has a revote signed later than the selected ballot, held by
  a `valid` row in the scoped area: `created_at` was changed so that an earlier
  ballot is selected;
- the history does not hold a selected row with the same voter and ballot.

Signed timestamps are whole seconds from the clock of the Windmill worker that
posted the log. Revotes signed in the same second are not ordered, and clock
skew between workers can make a legitimate revote look later. Later signed
revotes held only by `discarded` rows or rows in other areas cannot be selected
in this scope and are counted, not failed.

With `--without-cast-vote-history`, a replaced selected ballot exits `3`, and
removed or reordered revotes are not detected: the scoped rows alone cannot tell
them apart from a lost log write. The result is recorded as `cast_vote_history`
in `provenance.json`: `skipped`, or `checked` with
`signed_ballots_of_selected_voters` and
`later_signed_revotes_not_valid_in_scope`.

`--saved-mapping` and `--saved-mapping-sha512` are optional but must be given
together. They cross-check the saved `tally_session_contest` (exported as
`saved-mapping.json`) against the scope and, when it has annotations, against
the reconstruction:

| Annotation | Compared with |
| --- | --- |
| `session_id` | `base_batch` |
| `elegible_voters` | Size of the frozen eligibility list |
| `ballots_without_voter` | Reconstructed stage exclusions |
| `casted_ballots` | Reconstructed stage cast count |
| `votes_by_channel` | Reconstructed per-channel counts; `not_recorded` or `not_reproducible` when one side lacks it |
| `weight_bit_mask` | Declared batch offsets from `base_batch` |

A mismatch fails preparation. The result is recorded as `tally_annotations`
in `provenance.json`.

Preparation rejects scoped in-progress rows; reproduces latest-valid selection
and the frozen census join; preserves selected content; extracts the original
configuration and exact `Ballots` messages; and finds a unique signed log match
for each selected voter-pseudonym/full-ballot-hash pair. Byte-identical
duplicate log records for a pair are collapsed and counted in
`collapsed_identical_electoral_log_records`. A missing match, or several
differing records for the same pair, exits `3`, unless the history check above
already found a contradiction. The complete generated bundle must pass `ballot-audit` before
being written. This automates selection **from** the supplied frozen decision;
it does not independently reconstruct or authenticate that decision's history.

The output directory must be new and its parent must exist. It contains
`manifest.json`, `configuration.borsh`, `cast-votes.json`, `messages.json`,
`electoral-log.json`, `anchors.json`, `provenance.json`, and `selection.json`.
On Unix, directories are mode `0700` and files `0600`; files are not overwritten.
stdout gives aggregate counts. Source pins, accounting, and limitations are
retained in `provenance.json`, together with `tally_annotations`,
`board_public_key` (whether the board's signed `PublicKey` statements matched
the pinned hash, or none were on the board), and
`collapsed_identical_electoral_log_records`. `selection_accounting` includes
`stage_cast_count` and `stage_votes_by_channel`; the latter is `null` when a
counted row stores a non-string voting channel.

Generated `anchors.json` pins the prepared manifest/configuration for a repeat
check. Those hashes inherit trust only from the independently authenticated
sources and preparation record, and must not be used as the audit's own pins. They cannot retroactively prove historical
metadata integrity missing from the native receipt hash.

### Inspect a nonselected stored receipt privately

```sh
jq --arg receipt "$FULL_RECEIPT" \
  '.rows[] | select(.ballot_id == $receipt)' ./prepared-audit/selection.json
```

Reasons are `outside_scope`, `superseded_revote`, `discarded`,
`no_eligible_voter`, and `selected`, with latest scoped row references,
multiplicity, and stage counts. Only selected rows are
`selected_audit_verified`; other stored receipt labels are `not_checked`.
They have not had their receipt hashes or signed-log links verified. This
reconstruction does not authenticate archived exclusion JSONL. Keep it private.

## 4. Audit the prepared scope

`ballot-audit` accepts five files, two independent digest arguments, and
optional `--ballot-id` and `--selection` arguments. Both digests must be 128
lowercase hexadecimal characters.

```sh
ballot-audit \
  --manifest ./prepared-audit/manifest.json \
  --manifest-sha512 "$AUTHENTICATED_MANIFEST_SHA512" \
  --cast-votes ./prepared-audit/cast-votes.json \
  --configuration ./prepared-audit/configuration.borsh \
  --configuration-sha512 "$AUTHENTICATED_CONFIGURATION_SHA512" \
  --messages ./prepared-audit/messages.json \
  --electoral-log ./prepared-audit/electoral-log.json \
  --ballot-id "$FULL_RECEIPT" \
  --selection ./prepared-audit/selection.json
```

Authenticate the exact manifest/configuration bytes independently. For a bundle
created by step 3, retain the authenticated original source pins and preparation
record alongside its generated anchors. Do not treat checksums supplied by an
untrusted bundle as authentication.

Omit `--ballot-id` to report all selected receipts. With it, **every selected row
and batch is still checked**; only reported positions are filtered. A receipt
outside the selected scope is not proof that it was never cast. The report's
`lookup` field gives the outcome. The exit status is `3` unless it is
`selected`, but a non-empty `duplicate_selected_receipts` gives `1` whatever the
outcome:

| `lookup.outcome` | Meaning |
| --- | --- |
| `selected` | One selected row has this receipt; its `{batch, index}` positions follow. |
| `excluded` | `--selection` lists stored rows with this receipt, with their `reason`. The `ballot_id` labels are unverified stored labels. |
| `missing` | Not selected and not in `--selection` (`selection_searched` says whether it was supplied). |
| `ambiguous` | Several selected rows share the receipt. `prepare-ballot-audit` refuses such a selection (exit `1`), so this appears only for a bundle prepared another way. |

The selected-scope result does not reconcile every historical signed `CastVote`
log to a Hasura row. An accepted cast missing from both the supplied history
and tally inputs can escape this selected-set comparison. An unmatched historical
receipt with a stored row is **unexplained/incomplete**, not automatically a
lawful exclusion; a signed receipt that no stored row holds is a contradiction.
Use the optional historical-coverage check below for a separate
event/election-wide comparison across all areas; the unsigned outer
electoral-log area metadata is not sufficient.

### Exact prepared-file contract

- Manifest: `format_version: 1`, `scope`, `batches`, and complete `selected`.
  Each selected entry has `cast_vote_id`, `ballot_id`, `content_sha512`,
  `electoral_log_message_sha512`, and positive `multiplicity`.
- Cast votes: exactly the selected JSON-array rows, each containing
  `cast_vote_id`, `ballot_id`, `voter_id`, `voting_channel`, and `content`.
  Preserve the original content string, including whitespace. Escaping it for
  the outer JSON is valid; parsing/reserializing the inner ballot is not.
- Configuration: original raw Borsh `Configuration<RistrettoCtx>` artifact
  bytes, not JSON, base64 text, or the enclosing B3 message.
- Messages: exactly one original signed B3 `Ballots` message per declared
  batch, in a standard unpadded-base64 JSON array. No configuration, mix,
  decryption, or unrelated batch messages belong in this prepared file.
- Electoral log: exactly the selected, pinned original serialized messages,
  also in an unpadded-base64 JSON array. Extra, duplicate, missing, or reused
  evidence is rejected.

The native B3 CSV export's `message` column already uses unpadded base64.
Conversion must preserve its bytes; the CSV labels are not board provenance.
Neither excluded-ballot JSONL nor the receipt-only `step-cli` cast-vote export
is a replacement for the full-content inputs.

### Four different hashes and the signed bridge

1. Receipt: SHA-512 of the Borsh raw hashable ballot, **truncated to 32 bytes**
   and hex-encoded. It covers version, issue date, and decoded contests, but
   excludes config, ballot-style hash, and voter signing fields. It is not
   SHA-256 or a hash of JSON text.
2. Signed electoral-log ballot hash: the **full 64-byte** version of that same
   raw-ballot SHA-512. It still excludes the same metadata.
3. `content_sha512`: full SHA-512 of the original content string's UTF-8 bytes,
   binding all text to the manifest's separate anchor.
4. `electoral_log_message_sha512`: full SHA-512 of the original serialized
   whole-message bytes, binding the exact selected log evidence.

The existing [receipt implementation](https://github.com/sequentech/step/blob/d6d05a1cbaf9cc967c329005fa852fca10152a4e/packages/sequent-core/src/encrypt.rs#L545-L571)
provides the hashing rules. A newly created full-content digest does not by
itself prove when those bytes were recorded or validate signing fields inside
the ballot content. Unsupported ballot versions are rejected.

For each selected row, the audit verifies both electoral-log sender and system
signatures; requires the signed header's event/kind and body's election to
match scope; and compares the full ballot hash and voter pseudonym. The
pseudonym is SHA-512 of the **Borsh-serialized String** voter ID, not its plain
UTF-8 or JSON encoding. `CastVoteWithChannel` binds a signed channel; legacy
`CastVote` lacks that field, so `ONLINE` is an explicit reported compatibility
inference, not signed channel evidence.

Electoral-log signatures cover the statement only. Unsigned outer `user_id`,
`username`, `election_id`, `area_id`, and `ballot_id` are not identity/scope
proof. The audit does not use them as authority. Whole-message pinning does not
turn them into signed claims or independently establish the sender's identity.

### B3 checks and result meaning

The audit verifies the protocol-manager signature and configuration binding,
the pinned public-key hash, and SHA-512 of the **original artifact bytes**
against the `Ballots` statement's `CiphertextsHash`. Hashing a JSON rendering is
not equivalent. The explicit artifact comparison is necessary because the
baseline [`Message::verify` artifact hook is a no-op](https://github.com/sequentech/step/blob/d6d05a1cbaf9cc967c329005fa852fca10152a4e/packages/b3/src/messages/message.rs#L399-L418).

The recomputed receipt covers the whole ballot. Projection then selects the
named single-contest ciphertext or the consolidated multiple-contest
ciphertext. Exact per-batch **multisets and multiplicities** must match; one
matching ciphertext anywhere is insufficient. Order is not compared.

The command prints JSON with `scope`, `checked_cast_votes`, `checked_batches`,
`checked_electoral_log_messages`, `legacy_online_channel_inferences`,
`receipts`, `lookup` (with `--ballot-id`), `duplicate_selected_receipts`,
`privacy_warnings`, and an assurance statement. The assurance states that the
manifest and configuration pins must come from outside the bundle, and that
selected-scope results do not reconcile every historical log to Hasura.

`duplicate_selected_receipts` lists receipts carried by several distinct
selected cast votes: one encrypted ballot accepted for more than one voter. The
tally counts it once. Any entry makes the exit status `1`, though the report is
still printed. `prepare-ballot-audit` already fails with `1` on such a selection
and writes no bundle, so this list is non-empty only for a bundle prepared
another way.

`privacy_warnings` lists weighted batches with fewer than 5 ciphertexts
(`MIN_WEIGHT_BATCH_ANONYMITY`). Decrypted votes in such a batch are close to
individually attributable to the voters whose weight sets that bit, so do not
publish positions in it. Receipt locations use zero-based
`{batch, index}` positions. Identical ciphertexts are not uniquely attributable:
all matching positions are reported, not a unique row-to-position assignment.

Errors exit with the statuses above and print no passing report. Rejection cases
include malformed/unsupported inputs; wrong pins/content/receipts; duplicate
IDs/receipts/contests; missing selected rows; extra unselected evidence;
invalid signatures/event/election/pseudonym/channel/full hash; incorrect batch
mapping or multiplicity; and any omitted, added, duplicated, or substituted
ciphertext that changes an expected batch multiset. CLI errors suppress source
chains that could reveal malformed personal data.

## Optional: reconcile all-area cast history with signed logs

`audit-cast-history` is file-only and does **not** select latest votes, apply
eligibility, or inspect B3. Supply the complete tenant/event/election history
from `cast-vote-history.json`, not the area-scoped `cast-votes.json` or prepared
selected rows. Supply the full electoral-log export, not just selected messages.
Authenticate all three exact-byte SHA-512 pins independently:

```sh
audit-cast-history \
  --scope ./postgres-export/scope.json --scope-sha512 "$SCOPE_SHA512" \
  --cast-vote-history ./postgres-export/cast-vote-history.json \
  --cast-vote-history-sha512 "$CAST_VOTE_HISTORY_SHA512" \
  --electoral-log ./immudb-export/electoral-log.json \
  --electoral-log-sha512 "$ELECTORAL_LOG_SHA512" \
  --ballot-id "$FULL_RECEIPT"
```

The history array requires `id`, `tenant_id`, `election_event_id`, `election_id`,
`voter_id_string`, `content`, and `ballot_id`; nullable fields must be present.
Every row must belong to the pinned tenant/event/election. All areas, statuses,
and revotes are retained: area/status/timestamp are not selection filters here.
Missing voter/content, malformed or duplicate row UUIDs, unsupported ballots,
and a stored receipt inconsistent with the native ballot hash fail validation.

Before filtering, the command verifies every supplied message's sender/system
signatures against the single pinned system key. A `CastVote` header/body
mismatch in either direction is invalid. Matching signed event/election
statements are grouped by signed voter pseudonym plus **full** ballot hash;
unsigned outer area/user/receipt fields are never authority. Other verified
events/elections are counted as ignored. Archives using legitimate foreign or
rotated system keys are unsupported and fail closed, not proof of tampering.
JSON goes to stdout, with aggregate coverage, source pins, and receipt groups
containing row IDs, `signed_log_records`, `distinct_signed_log_message_bytes`,
`distinct_signed_statements`, `duplicate_log_message_records`, and
`classification`. Voter IDs, pseudonyms, and content are not printed:

- `matched` or `matched_repeated_logs`: a row has signed matching evidence.
  Byte-identical repeated records do not prove distinct events.
- `matched_ambiguous_row_attribution`: multiple stored rows share the same
  pseudonym/full-hash pair, so the log cannot identify which row it describes.
- `matched_ambiguous_log_occurrences`: distinct complete messages share the
  pair. Counts cannot establish one-to-one row/event correspondence; even
  differing unsigned wrappers do not prove separate signing events.
- `signed_log_without_hasura_row`: a contradiction. The success log is posted
  only after the row commits, so the row was removed or its content replaced.
- `hasura_row_without_signed_log`: a vote to audit, not a lawful
  tally-selection exclusion. The log write may have been lost.

Omit `--ballot-id` to report every group. With it, the entire history is still
checked; only reported groups are filtered. Exit `0` means consistent supplied
coverage, with outcome `success` when some rows have no signed log; exit
`3` means ambiguous row/log attribution, or a requested receipt absent from the
supplied evidence. Exit `1`
with a JSON report (`outcome: contradicted`) means at least one
`signed_log_without_hasura_row` group; it takes precedence over `3`. Exit `1`
without a report means failed signatures, hashes, or digests, and `4` means
invalid or unsupported input or a malformed pin. Wrappers that
read `2` as incomplete must be updated: `2` is now usage only.

Native success logging is best effort, so a row without a signed log is **not
proof of tampering**. Even exit `0` does not establish historical completeness:
an event absent from both supplied sources is undetectable here. Nor does this
check authenticate source history, prove immudb transaction inclusion or
consistency, establish a cross-database atomic snapshot, or prove eligibility
or tally inclusion. Retain the independent provenance and selected-scope audit.

## Selection, multiplicity, and exclusion boundaries

### Reproduce the historical predicate, not a convenient subset

Native selection uses `created_at DESC NULLS LAST, id DESC` per scoped voter.
Any valid row takes precedence over discarded rows; the latest discarded is
retained for exclusion auditing only when no valid exists. An unresolved
in-progress row blocks extraction.
[Selection source](https://github.com/sequentech/step/blob/d6d05a1cbaf9cc967c329005fa852fca10152a4e/packages/windmill/src/services/cast_votes.rs#L103-L159).

The frozen tally-eligibility predicate requires the event realm, no service
account (`service_account_client_link IS NULL`), enabled status, matching
`area-id`, and `authorized-election-ids` matching the election **alias** or SQL
NULL. An absent attribute qualifies; an empty string is not automatically NULL.
There is no channel predicate in this query.
[Eligibility and multiplicity source](https://github.com/sequentech/step/blob/d6d05a1cbaf9cc967c329005fa852fca10152a4e/packages/windmill/src/services/users.rs#L349-L437).

Weights use the numeric minimum of nonempty `vote-weight` attributes, default
one; malformed numbers fail. Delegation counts matching `delegate-vote-to`
attribute rows targeting the voter's username, excluding service accounts.
The native delegation subquery has **no realm/enabled/area/election filters**;
do not silently add them. Preserved source attributes distinguish disabled,
area mismatch, and authorization failures; `no_eligible_voter` alone cannot.

Channels come from `annotations.voting_channel`; missing/null defaults to
`ONLINE`, with explicit values limited to `ONLINE`, `KIOSK`, `TELEPHONE`, or
`EARLY_VOTING`. Channel-related discard decisions occurred upstream; do not
invent an additional tally-time channel exclusion.

### Exact contribution rules

- Unweighted: multiplicity is one, with one ciphertext in the base batch.
- Delegated: multiplicity is `1 + delegate_count`, repeated in the base batch.
- Weighted: multiplicity is weight, from one through `100000`. Each set bit `b`
  contributes once to `base_batch + b`. Weight five contributes once at offsets
  zero and two, not five times to the base batch. Later tally multipliers
  `2^b` are outside this command's checks.

The declared batch set must equal all selected contributions. An empty scope
still requires one empty base batch. Zero multiplicities, invalid unweighted
counts, unsupported weights, and arithmetic overflow fail. Neighboring areas
must not be swept into an arbitrary batch range.

### An absent receipt is not automatically tampering

- Authorization, channel/time, parsing, receipt, proof, or signature rejection
  can happen before accepted storage, without a stored row/exclusion entry.
- Committed `discarded` status and historical evidence explain that stage;
  in-progress is unresolved. Existing electoral-log writes are best effort:
  missing signed evidence makes the ballot a vote to audit, not automatically
  fraud.
- Superseded rows have zero stage exclusion count. Only the selected latest
  discarded row, or latest valid row without eligible membership, contributes
  one exclusion and one channel participation count. Included channel counts
  use multiplicity; included cast counts are one except under delegation.
- Archived `encrypted-ballots.jsonl` covers selected `discarded` and
  `no_eligible_voter` cases, not all historical requests. It strips signing
  fields, omits a separate original stored receipt, and can replace malformed
  content with an error marker and raw SHA-256, **not** the receipt hash.
  [Archive format](https://github.com/sequentech/step/blob/d6d05a1cbaf9cc967c329005fa852fca10152a4e/packages/windmill/src/services/ceremonies/auditable_ballots.rs#L20-L74).
- Malformed selected ciphertexts abort rather than become legitimate new
  exclusions. Missing batches are failures, not zero votes.
- Post-decryption conversion/decode failures and semantic invalid, declined,
  blank, or valid classifications are separate. An included ciphertext need
  not contribute a candidate vote. This workflow does not change Velvet or
  attribute aggregate post-mix categories to individual receipts.

## Synthetic examples and operational limits

From the configured Rust development environment's `packages` directory, these
opt-in tests generate synthetic data only. Choose new output directories:

```sh
BALLOT_AUDIT_PREPARATION_FIXTURE_DIR=/path/new-preparation-demo \
  cargo test -p ballot-audit --test prepare export_synthetic_preparation_inputs -- --ignored

BALLOT_AUDIT_FIXTURE_DIR=/path/new-audit-demo \
  cargo test -p ballot-audit --test audit export_synthetic_demo_bundle -- --ignored

BALLOT_AUDIT_HISTORY_FIXTURE_DIR=/path/new-history-demo \
  cargo test -p ballot-audit --test history export_synthetic_historical_inputs -- --ignored
```

The first writes the six preparation sources and `source-anchors.json`; the
second writes the five prepared audit inputs, invalid variants, and
`anchors.json`. The third writes `valid`, `missing-row`, and `invalid-signature`
history examples with source pins and expected outcomes. Use their actual
filenames with the commands above. These freshly generated hashes are
**synthetic test anchors**, not a method for creating trusted historical
election evidence.

Acquisition/preparation/audit currently retain complete arrays and comparison
data in memory; paginated ImmuDB reads do not make the exporter streaming.
Provision sufficient memory. Validated scope boundaries are appropriate;
arbitrary selected-row partitions or omitted batches undermine reconciliation.
The history check requires the whole event/election across areas, not separate
area subsets.
No throughput or maximum-election-size claim is implied by the examples.

Keep voter IDs, receipts, cast-vote IDs, frozen census records, and signed logs
private; logs may contain IP/country and other personal metadata. The audit
report omits voter IDs/channels but still contains linkable receipt/row IDs.
See *Publishing results* below.
Its positions stop **before the shuffle**. Do not track an individual voter's
ciphertext through the mixnet to an identified decrypted ballot.

## Publishing results

| Safe to publish | Do not publish |
| --- | --- |
| Aggregate counts (`checked_*`) and the exit status | Voter IDs and pseudonyms |
| SHA-512 digests of inputs and pins | `cast_vote_id` values and receipts tied to a voter |
| Tool build and source commit | Receipt `{batch, index}` locations in batches listed in `privacy_warnings` |
| | Bundles, `selection.json`, `cast-votes.json`, `cast-vote-history.json`, electoral-log exports, `keycloak-source.json`, `eligibility-reasons.json` |

## Troubleshooting

Exit statuses are in brackets.

| Message or status | Cause and fix |
| --- | --- |
| `... SHA-512 pin must be 128 lowercase hexadecimal characters` [4] | The pin is uppercase, truncated, or has whitespace. Recompute with `shasum -a 512` and lowercase it. |
| `manifest digest mismatch`, `configuration digest mismatch`, `... source digest mismatch`, `scope digest mismatch` [1] | The file differs from the pinned bytes. Do not repin from the bundle; re-obtain the file or the pin from the authenticated source. |
| `saved batch set differs from pinned scope` [1] | `batches` does not equal the batches implied by `base_batch` and the saved weight mask. Rebuild it from the saved mapping. |
| `saved tally mapping differs from pinned scope`, `saved base batch differs from pinned scope`, `saved multiplicity policy differs from pinned scope`, or another `... differs from pinned scope` [1] | The scope names a different tally, contest, area, base batch, board or policy than the saved tally. Check the scope against the authenticated tally record. |
| `combined weighted and delegated voting is unsupported`, `unsupported saved tally configuration` [4] | The saved tally uses a setup these commands do not support, so it cannot be audited with them. |
| `weighted saved mapping lacks a weight bit mask` [3] | The weighted tally mapping has no `annotations.weight_bit_mask`. Obtain a mapping saved after the tally ran. |
| `invalid saved weight bit mask` [4] | The mask is zero or outside the supported weight bits. |
| `non-default keys ceremony requires an independently authenticated --environment-slug` [4] | Pass `--environment-slug` with the authenticated deployment slug. Do not edit the ceremony data. |
| `restored B3 board has no configuration or scoped ballots`, `missing B3 batch` [3] | The restored board or blob root lacks a declared batch. Check the restore and `--b3-blob-root`. |
| `selected cast vote has no signed record while its voter has another signed ballot ...` [3] | Without the history, a lost log write and a replaced row look the same. Rerun with `--cast-vote-history` instead of `--without-cast-vote-history` to tell them apart. A selected vote without any signed record of its voter is a vote to audit, not an error. |
| `a selected cast vote's ballot is signed in the electoral log for another voter` [1] | The signed log names the ballot for another voter. Keep the evidence and escalate. |
| `a selected voter has a signed cast vote that no stored cast vote holds ...` [1] | A row the signed log proves was committed has been removed or its content replaced. Keep the evidence and escalate. |
| `a selected voter has a later signed revote held by a valid scoped cast vote ...` [1] | The stored `created_at` order disagrees with the signed log, so an earlier ballot was selected. If the timestamps are seconds apart across workers, check their clocks before escalating. |
| `cast-vote history does not hold a selected cast vote ...` [1] | The history and scoped cast votes come from different snapshots or one was altered. Re-export both in one acquisition. |
| `scoped electoral-log signature verification failed` [1] | A signed cast-vote record fails its sender or system signature, or the scope pins the wrong `electoral_log_system_public_key`. Check the key against its authenticated source; if it is right, keep the evidence and escalate. |
| `pinned public key hash differs from the board PublicKey statement` [1] | `public_key_sha512` is not the key published on this board. Check the pin against its authenticated source; if it is right, keep the evidence and escalate. |
| `... ballot receipt(s) are shared by several selected cast votes ...` [1] | One encrypted ballot was accepted and counted for more than one voter. No bundle is written. Keep the evidence and escalate. |
| `selected cast vote has ambiguous signed electoral-log evidence` [3] | Several differing signed records share the voter pseudonym and ballot hash. Identical records are collapsed; differing ones are not. |
| `scoped in-progress cast vote blocks preparation` [3] | A scoped row is still `in-progress`. Restore a snapshot taken after it resolved. |
| `saved eligible voter count differs ...`, `saved cast ballot count differs ...`, `saved ballots without voter differ ...`, `saved votes by channel differ ...`, `saved weight bit mask differs ...` [1] | The saved tally annotations disagree with the reconstruction: usually a mismatched snapshot, a wrong frozen eligibility file, or a mapping from another time. |
| `... does not support TLS-required connections`, `remote database connections are refused`, `use a loopback IP, not a hostname` [4] | Connections must be loopback or an absolute Unix socket, without `sslmode=require`. Restore locally instead. |
| `connections file must not grant group or other access` [4] | Run `chmod 600 connections.json`. |
| `cannot create new private output directory`, `output directory already exists` [4] | Choose a new output path whose parent exists. |
| `tally input multiset mismatch ...` [1] | The B3 `Ballots` input differs from the selected set. Keep the evidence and escalate; do not retry with regenerated inputs. |
| Exit `3` with a JSON report | Evidence is incomplete or the receipt is not selected. Read `lookup` or the group classifications. |
| Exit `1` with an `audit-cast-history` report | `outcome: contradicted`: a signed receipt has no stored row. Read the `signed_log_without_hasura_row` groups and escalate. |
| `required checks failed or were incomplete` (Braid `verify`) | A batch check is false or unpopulated, a batch lacks plaintexts, or `--batches` differs from the verified set. |

## Universal verification remains separate

Braid's existing verifier uses gRPC, not raw SQL/files. A local B3 server over
copied evidence can support separate verification without live Hasura,
Windmill, or Keycloak. However, its startup calls `create_index_ine`, and
`blob_root` reads can create/cache files. Preserve originals and use disposable
working copies; no dedicated immutable/read-only B3 server mode or complete
file-only universal-verification adapter is supplied here.

The reviewed baseline printed a summary and could return success with
unestablished required checks. The accompanying verifier fix preserves the
summary, then returns an error/nonzero CLI status if any required root or
descendant batch check is false or unpopulated, if any batch with `Ballots`
lacks `Plaintexts`, or if the board has no batches. The new optional
`--batches 1,2,3` requires verification of exactly those batches: a missing
or additional verified batch fails. Braid verifies every batch on the board, so
pass the manifest's `batches` plus those of any other tally on the same board;
the manifest's list alone fails when the board holds other tallies.
Without it, a batch missing from the board is not detected unless it has
`Ballots`, and extra verified batches are accepted. Still inspect its individual
results and intended scope. That fix does not authenticate archive completeness
or add receipt/census reconstruction to Braid.

A passing input audit proves consistency with the authenticated selected-set
and byte anchors, including signed log links and exact B3 input counts. It does
not by itself prove historical eligibility, voter intent, encryption correctness,
public-key construction, immudb history, mixing/decryption, or final counting.
