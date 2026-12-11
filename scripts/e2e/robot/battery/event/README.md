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

## Stack work per run (lane-stack, 242 cases)

Counted from the dry-run of this directory; each configured event is imported once and published once.

| Suite | Imports | Key ceremonies | Publications | Tallies |
|---|---|---|---|---|
| Configured events A to H (shared by 5 read-back suites) | 8 | 0 | 8 | 0 |
| `settings-refused-at-import.robot` | 51 refused | 0 | 0 | 0 |
| `event-policies-in-service.robot` | 7 (1 refused) | 2 | 2 attempted + 2 in opening | 0 |
| `voting-channels.robot` | 2 | 2 | 2 in opening | 0 |
| `results-website.robot` | 2 | 0 | 0 | 0 |
| `tenant.robot` | 0 | 0 | 0 | 0 |
| **Total** | **70** | **4** | **14** | **0** |

Before the shared-event changes the shard did 76 imports (the four language and cast vote log
cases and the two election channel read-backs each imported their own event), with the same 4
ceremonies, 14 publications and no tally. The browser companion `event-branding-in-portal.robot`
(lane-browser) adds 9 imports and 9 ceremonies in its own lane.

Every suite sets a `Test Timeout`: 2 minutes for the tenant, 5 for refusals and results website,
10 for read-back suites (the first case may import and publish a configured event), 15 for cases
that run a key ceremony.
