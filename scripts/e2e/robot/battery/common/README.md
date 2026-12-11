<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Shared battery keywords

`BatteryElection.py` drives one synthetic election event per Robot case on the
isolated stack that `scripts/e2e/run.sh` starts (lane `lane-stack`). Import it
from a suite in `battery/<dir>/`:

```robotframework
*** Settings ***
Library          ../common/BatteryElection.py
Test Teardown    Remove the local fixture and CLI session
```

## Starting point

`A synthetic election event with 3 eligible voters` builds the release's
exported fixture (`packages/voting-load/fixtures/election.json`) through
`scripts/e2e/journeys/fixtures.py`: one election "City council", one
plurality contest "Council seats" (1 of Alice, Bob, Carol), one area "Council
district", synthetic voters numbered from 1. The baseline enables only the
online channel and disables the grace period. Every other setting keeps the
fixture's value; read it back rather than assuming it.

## Keywords

Setting owners are `event`, `election`, `contest`, `area` and `candidate`,
optionally followed by an English name (`candidate Alice`). Paths are dotted
(`presentation.grace_period_policy`); a number indexes a list and
`candidates[Alice]` picks a list item by English name. Values are JSON when
they parse (`2`, `true`, `null`, `"text"`), otherwise plain text.

| Keyword | Effect |
| --- | --- |
| `A synthetic election event with ${n} eligible voters` | New fixture document |
| `The ${owner} setting "${path}" is ${value}` | Author a setting in the fixture |
| `The fixture leaves out the ${owner} setting "${path}"` | Remove a key, to test the absent value |
| `Apply fixture settings    election.num_allowed_revotes=2` | Several settings; `candidate:Alice.path=...` |
| `The administrator imports the election event` | `step-cli step import-election --is-local`, then census import |
| `Importing the election event should be refused` | Same import, expected to fail; keeps step-cli's error messages with the reason lines that follow them (an invalid slate's `- <reason>`), without the stack backtrace, and the `Error:` lines the failed import task wrote to `tasks_execution` |
| `The import refusal should report "${reason}"` | The refusal's own reason, e.g. a serde message from the import task; step-cli alone only says the task failed. Matches Debug-formatted logs too, whose quotes arrive escaped (`\"`) |
| `The stored ${owner} setting "${path}" should be ${value}` | Hasura row read-back |
| `The stored ${owner} has no "${path}" setting` | Absent or null after import |
| `The stored ${owner} settings should be    path=value ...` | Several read-backs |
| `The effective configuration is recorded in the log` | Logs stored event, election, contest and area rows |
| `The trustees complete the automatic key ceremony` | `start-key-ceremony --automatic` |
| `The administrator publishes the ballot` | `publish`, waits for the published style |
| `The published ballot style setting "${path}" should be ${value}` | Reads the published `ballot_eml` of the election |
| `The administrator prepares the election and opens online voting` | Ceremony, publish, event-wide OPEN |
| `The administrator sets online voting to ${status}` | `update-event-voting-status` |
| `The administrator sets online voting of the election to ${status}` | `update-election-voting-status`, must succeed |
| `The administrator tries to set online voting of the election to ${status}` | Records the outcome |
| `The status change should be accepted` / `... refused` | Checks the last status change |
| `The stored online voting status of the election should be ${status}` | Election row read-back |
| `Voter ${n} signs in` | Keycloak browser login on the event realm |
| `Voter ${n} casts a ballot for Alice` | Encrypts with `step-cli load encrypt`, sends `InsertCastVote`; must be accepted |
| `Voter ${n} tries to cast a ballot for Alice,Bob` | Records the outcome; an empty list is a ballot with no selection |
| `The ballot should be accepted` | Last cast accepted |
| `The ballot outcome should be refused` | Refused with any code: asserts the refusal only, never its reason |
| `The ballot should be refused with "${code}"` | GraphQL `extensions.code`, e.g. `InsertFailedExceedsAllowedRevotes` |
| `The refusal should mention "${text}"` | Text in the refusal message of the last cast, status change or import |
| `Voter ${n} should have ${k} stored ballots` | The voter's own `GetVoterStatus` view |
| `The ballot box of the election should hold ${k} ballots` | Valid `cast_vote` rows (admin) |
| `The administrator completes the tally` | `start-tally` and its result rows |
| `The administrator closes voting and completes the tally` | Event-wide close first if needed |
| `There should be ${v} valid ballots, ${b} blank ballots and ${i} invalid ballots` | `results_contest` |
| `The candidate totals should be    Alice=1    Bob=0` | `results_contest_candidate` |
| `The elected candidates in order should be    Alice` | Winning positions |
| `Remove the local fixture and CLI session` | Teardown |
| `Archive the election event and remove the local fixture` | Teardown for a case that leaves a key ceremony or tally running on an event it imported itself: archives the event so the trustees' board review skips it. Never use it for events shared between cases |

## From another Python library

```python
from robot.libraries.BuiltIn import BuiltIn
election = BuiltIn().get_library_instance("BatteryElection")
election.document          # fixture JSON before import; edit freely
election.event, election.election, election.contest   # IDs after import
election.stored(owner, path)          # stored value or settings.MISSING
election.published_style()            # published BallotStyle JSON
election.cast(voter_number, "Alice")  # Outcome(accepted, code, message)
election.step(*step_cli_args, check=False)  # (exit status, output)
```

Never log tokens, passwords, CLI configuration or ballot plaintexts. CLI
sessions and the census live in a private temporary directory that the
teardown removes; the Robot output directory is uploaded by CI.
