<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Event, tenant and candidate configuration

Suites for the release/10.1 event, event presentation, language, voting channel, tenant and
candidate settings. `evidence.json` maps every case to its index row, layer and state.

## Shared configured events

Cases that only read an imported event use the configured events A to H in
`configured-events.json`. `EventContracts.configured(name)` imports and publishes one of them the first
time any case asks for it, in whatever order or selection the cases run, and keeps it for the rest of
the Robot process. A failed import or publication is kept too: every later case that needs the same
event fails at once with the first error instead of importing again. Each case can still be run alone
by name.

Cases that change product state (publish, archive, open voting, cast, configure the results website,
write the tenant) use their own event, imported in the case.

## Stack work per run (lane-stack, 261 cases)

Counted from the dry-run of this directory; each configured event is imported once and published once.

| Suite | Imports | Key ceremonies | Publications | Tallies |
|---|---|---|---|---|
| Configured events A to H (shared by 5 read-back suites) | 8 | 0 | 8 | 0 |
| `settings-refused-at-import.robot` | 51 refused | 0 | 0 | 0 |
| `event-policies-in-service.robot` | 9 (1 refused) | 4 | 2 attempted + 4 in opening | 0 |
| `voting-channels.robot` | 2 | 2 | 2 in opening | 0 |
| `results-website.robot` | 2 | 0 | 0 | 0 |
| `tenant.robot` | 0 | 0 | 0 | 0 |
| **Total** | **72** | **6** | **16** | **0** |

Before the shared-event changes the shard did 76 imports (the four language and cast vote log
cases and the two election channel read-backs each imported their own event), with 4
ceremonies, 14 publications and no tally (the two public ballot lookup cases, added since, import, open and publish their own events). The browser companion `event-branding-in-portal.robot`
(lane-browser) adds 9 imports and 9 ceremonies in its own lane.

## Telephone and kiosk channel flags

Here import stores both flags and they read back (rows marked `read-back`). The kiosk flag also has
behaviour cases in the voter-browser lane (below); the telephone flag has none. For the online flag it also proves the channel check: the cast path refuses a ballot
through a channel the election does not offer (windmill `services/insert_cast_vote.rs:1297-1302`),
seen with a real online ballot in `voting-channels.robot`.

Release 10.1 decides a ballot's channel from the Keycloak client that issued the voter's token
(sequent-core `services/authorization.rs:27-46`). A token from `ivr-voting` is a telephone cast, and
one from `voting-portal-kiosk` or `onsite-voting-portal` is a kiosk cast. Harvest's
`/insert-cast-vote` (`harvest/src/routes/insert_cast_vote.rs:35-59`) passes that channel to the check.
These STEP pieces are public: the synthetic fixture realm carries `ivr-voting` with a direct-grant
flow of date of birth and PIN (`packages/voting-load/fixtures/election.json:551,1242,2590`), whose
authenticator is `MultiAttributePasswordDirectGrantAuthenticator` (`packages/keycloak-extensions/
message-otp-authenticator/.../MultiAttributePasswordDirectGrantAuthenticator.java:56`).

The telephone client itself is not in STEP. The call flow, the Connect handler and `ivr-cli` belong to
the private `beyond` submodule (`.gitmodules`; `.devcontainer/devcontainer.json:103-107` grants access to
the private repository). STEP's own telephone load test needs that `ivr-cli`
(`packages/step-cli/scripts/run_telephone_load_test.py:26-29,58-75`). The admin portal's IVR emulator
loads a wasm module that is not in this repository (`admin-portal/src/providers/
IvrEmulatorContextProvider.tsx:25-27`; only its type declarations are in `src/services/generated`).
Calling `/insert-cast-vote` with a hand-made `ivr-voting` token would test a stand-in for the client,
not the client, so the battery has no telephone cast and its telephone rows stay read-backs. An
ordinary telephone cast and tally belongs to a run that drives the released simulator: the opt-in
`scripts/e2e/robot/telephone/telephone-voting.robot`, outside the battery and every default lane, places
calls with the public load test driver and the operator's `ivr-cli`, then checks the stored channel
and a tally with written expected counts. It has never run and is not evidence for any row here:
`ivr-cli` does not build against STEP `110a58a10ea3` at either the pinned Beyond revision `b441a07c` or
the Beyond `release/10.1` tip `4111bc32`, and no released `ivr-cli` binary exists
(`scripts/e2e/robot/telephone/README.md`, Status, with the exact command, error and how to run the case
once a compatible simulator exists).

Kiosk voting has no private dependency: it is the release voting portal signed in through the
`voting-portal-kiosk` client (`voting-portal/src/providers/AuthContextProvider.tsx:14-15,61-63`). The
voter-browser lane drives it in `portal/ballot-layout.robot`: K1a (election kiosk flag `true`, a voter
signing in at the kiosk entry casts and the stored cast vote carries voting channel `KIOSK`) and K1b
(flag `false`, the same sign-in finds the election closed and nothing is stored). `portal/evidence.json`
maps them as `portal-behaviour` for `voting_channels.kiosk`.

## Why an import refuses a value

Most values in `settings-refused-at-import.robot` pass harvest's check of the file and are refused by
the import task. The task log keeps the step that failed ("Error inserting election event" or "Error
inserting candidates") but not serde's reason (windmill `services/import/import_election_event.rs:2087`
formats the error with Display), and step-cli says only that the task failed. Those cases check the
step, step-cli's answer and that no election with the case file's external id was stored; the suite's
first case imports the unchanged file as the accepted control and finds it by that id. The reason is
read in lane-core by `settings-refused-by-ballot-builder.robot` (43 cases, no stack, evidence layer
`core-library`, values marked `core-library refusal reason:` so they do not stand for the import
refusal): the release ballot style builder parses the same typed structs and reports serde's reason.
The event channel flags are not read by that builder and have only the import refusal. Values that fail harvest's own check of the file
(archive, audit and candidate visibility flags, a missing encryption protocol) keep their reason in the
import case, because step-cli prints harvest's answer.

Every suite sets a `Test Timeout`: 2 minutes for the tenant, 5 for refusals and results website,
10 for read-back suites (the first case may import and publish a configured event), 15 for cases
that run a key ceremony.
