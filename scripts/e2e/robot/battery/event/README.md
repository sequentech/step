<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Event, tenant and candidate configuration

Suites for the OVCS event, event presentation, language, voting channel, tenant and candidate
settings, including the OVCS-only policies (receipts, ballot box seals, voter credentials, the
electoral log signer, ballot identity, voter file integrity, time zones, lifecycle policies and the
tenant log time zone). `evidence.json` maps every case to its index row, layer and state.

## Shared configured events

Cases that only read an imported event use the configured events A to H and P in
`configured-events.json`. `EventContracts.configured(name)` imports and publishes one of them the first
time any case asks for it, in whatever order or selection the cases run, and keeps it for the rest of
the Robot process. A failed import or publication is kept too: every later case that needs the same
event fails at once with the first error instead of importing again. Each case can still be run alone
by name.

Event A uses the manual ceremony policy. OVCS requires a real ceremony key for its
publication; release 10.1 publishes it without one. Event P isolates forensic storage, which
needs a pseudonymous event, signed receipts and signed ballots. Event B keeps unsigned voting.

## Two products

The same suites serve `ovcs` and `release-10.1` (step-robot's `libraries/product.rs`). Cases only one
product supports carry `product:ovcs` or `product:release-10.1`, and each lane excludes the other
product's tag. In `configured-events.json` a configured event's `product:<name>` block holds the
settings only that product declares (OVCS receipts, time zones, lifecycle and other P5 policies;
release 10.1 number format, page title, tab icon and platform branding). `EventContracts.owners`
writes them after the shared settings, and only for that product. On release 10.1 the import task
cases check the failed step only: its task log drops serde's reason.

Cases that change product state (publish, archive, open voting, cast, close voting, import a census,
configure the results website, write the tenant, export the tenant log) use their own event, imported
in the case.

## Stack work per run (lane-stack, 310 cases)

Counted from the dry-run of this directory; each configured event is imported once and published once.

| Suite | Imports | Key ceremonies | Publications | Tallies |
|---|---|---|---|---|
| Configured events A to H and P (shared by 5 suites) | 9 | 1 | 9 | 0 |
| `settings-refused-at-import.robot` | 76 (75 refused) | 0 | 0 | 0 |
| `ballot-box-and-privacy-policies.robot` | 14 (1 refused) + 3 census imports | 5 | 3 attempted + 5 in opening | 0 |
| `event-policies-in-service.robot` | 7 | 2 and 1 refused | 3 attempted + 2 in opening | 0 |
| `voting-channels.robot` | 2 | 2 | 2 in opening | 0 |
| `results-website.robot` | 5 | 0 | 0 | 0 |
| `tally-results-database.robot` (configured event T, shared) | 1 | 1 | 1 in opening | 1 |
| `tenant.robot` | 0 (3 tenant log exports) | 0 | 0 | 0 |
| **Total** | **114** | **11 and 1 refused** | **25** | **1** |

The three seal cases also wait for windmill's seal task (beat, every minute) to publish the seals.
The browser companion `event-branding-in-portal.robot` (lane-browser, 6 cases) imports its own
events in its own lane. `settings-refused-by-ballot-builder.robot` (lane-core, 43 cases) needs no
stack.

## Telephone and kiosk channel flags

Here import stores both flags and they read back (rows marked `read-back`). The kiosk flag also has
behaviour cases in the voter-browser lane (below); the telephone flag has none. For the online flag it also proves the channel check: the cast path refuses a ballot
through a channel the election does not offer (windmill `services/insert_cast_vote.rs:1598-1601`),
seen with a real online ballot in `voting-channels.robot`.

OVCS decides a ballot's channel from the Keycloak client that issued the voter's token
(sequent-core `services/authorization.rs:27-46`). A token from `ivr-voting` is a telephone cast, and
one from `voting-portal-kiosk` or `onsite-voting-portal` is a kiosk cast. Harvest's
`/insert-cast-vote` (`harvest/src/routes/insert_cast_vote.rs:35-59`) passes that channel to the check.
These STEP pieces are public: the synthetic fixture realm carries `ivr-voting` with a direct-grant
flow of date of birth and PIN (`packages/voting-load/fixtures/election.json:551,1242,2590`), whose
authenticator is `MultiAttributePasswordDirectGrantAuthenticator` (`packages/keycloak-extensions/
message-otp-authenticator/.../MultiAttributePasswordDirectGrantAuthenticator.java:56`).

The telephone client itself is not in STEP: the call flow, the Connect handler and `ivr-cli` belong
to the private `beyond` submodule. `ivr-cli` builds from that submodule's OVCS revision with
`cargo build --locked -p ivr-cli --bin ivr-cli` in `beyond/packages`, without patches; no Beyond
sources or binaries enter STEP or public CI. The telephone case
`scripts/e2e/robot/telephone/telephone-voting.robot` stays opt-in, outside the battery and every
default lane. The battery has no telephone cast, so the telephone rows here remain read-backs or
open.

Kiosk voting has no private dependency: it is the OVCS voting portal signed in through the
`voting-portal-kiosk` client (`voting-portal/src/providers/AuthContextProvider.tsx:14-15,61-63`). The
voter-browser lane drives it in `portal/ballot-layout.robot`: K1a (election kiosk flag `true`, a voter
signing in at the kiosk entry casts and the stored cast vote carries voting channel `KIOSK`) and K1b
(flag `false`, the same sign-in sees “Not started” with no vote button and nothing is stored). `portal/evidence.json`
maps them as `portal-behaviour` for `voting_channels.kiosk`.

## Why an import refuses a value

OVCS refuses a value in one of two places. Harvest first checks the file with sequent-core
`election_config::validate` (`harvest/src/routes/insert_election_event.rs:180-190`, "Error checking
import"): unknown election orders, cast vote log policies, electoral log signers and screen capture
policies, receipts and their check period, ballot identity and its pseudonym combinations, and an
event with no way of voting open. step-cli prints that answer, so those cases check the reason.
Other values pass that check and are refused by the import task, when windmill writes the event and
its candidates through the typed structs. A successful database rollback returns the original
error (`services/providers/transactions_provider.rs`). The import adds context
(`services/import/import_election_event.rs:2994`) and the task logs the chain with `{:#}`
(`tasks/import_election_event.rs:253`), so those cases check the failing step ("Error inserting
election event" or "Error inserting candidates") and serde's own reason, step-cli's answer and that
no election with the case file's external id was stored; the suite's first case imports the
unchanged file as the accepted control and finds it by that id.

`settings-refused-by-ballot-builder.robot` (43 cases, lane-core, evidence layer `core-library`,
values marked `core-library refusal reason:` so they do not stand for the import refusal) shows the
same structs give the same reason without a stack: the OVCS ballot style builder parses them and
reports serde's reason. The event channel flags are not read by that builder.

## Inert options

`event.presentation.publish_policy` and `tenant.settings.{sms, mail, schedules, schedulesIds}` keep
their read-back cases as a storage contract, and an `unreachable` entry records that no OVCS code
decides on them (declaration and search cited in `evidence.json`). `event-policies-in-service.robot`
also shows the ignored path for `publish_policy`: an after-lockdown event still publishes before
lockdown. The event presentation and tenant settings are also copied whole into the tally results
database and the tenant configuration export; that carry-through is storage, not behaviour.

Every suite sets a `Test Timeout`: 8 minutes for the tenant (log exports), 5 for refusals and results website,
10 for read-back suites (the first case may import and publish a configured event), 15 for cases
that run a key ceremony or wait for ballot box seals.
