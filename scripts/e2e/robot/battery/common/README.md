<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Shared battery keywords

`BatteryElection.py` drives one synthetic election event per Robot case on the
isolated OVCS stack (lane `lane-stack`): native trustees, the B4 board and the
OVCS GraphQL schema and step-cli. Import it
from a suite in `battery/<dir>/`:

```robotframework
*** Settings ***
Library          ../common/BatteryElection.py
Test Teardown    Remove the local fixture and CLI session
```

## One battery, two products

The stories and libraries are the same files on the `ovcs` and `release/10.1`
branches. `scripts/e2e/product` (one line: `ovcs` or `release-10.1`) names the
branch's product; `STEP_E2E_PRODUCT` overrides it, and `product.py` reads it
(`product()`, `is_ovcs()`). A case only one product supports carries the tag
`product:ovcs` or `product:release-10.1` (a whole suite through `Test Tags`);
an untagged case runs on both. `scripts/e2e/run-battery.sh` and
`step-robot select` exclude `product:<the other product>` in every lane
and export `STEP_E2E_PRODUCT` into the driver (`step-robot product` prints the
product, and with `--exclude` the tag to leave out); `step-robot check-harness`
checks the tags and partitions each product's selection into the CI shards, and
`step-robot coverage` counts only the product's own cases and index rows.
Where the products differ, a library branches on `is_ovcs()` so the story
stays the same: here the stored ballots and their channels (OVCS reads each
voter's `get_voter_cast_votes` and the election statistics, release 10.1 the
administrator's `sequent_backend_cast_vote` rows), the ballot box seal wait
before a tally and the second early-voting area (OVCS only), and the cause of a
failed import task (`the failed import task should give the cause`, checked on
OVCS only).

## Starting point

`A synthetic election event with 3 eligible voters` builds the platform's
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
| `The ballot box of the election should hold ${k} ballots` | Accepted ballots of the election in `stored_ballots()` |
| `Every stored ballot of the election should be recorded on the ${channel} channel` | `voters_by_channel(election)` is exactly `{channel: voters with an accepted ballot}` |
| `The administrator completes the tally` | Waits for the ballot box seals when the event seals at close, then `start-tally` and its result rows |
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
election.stored_ballots()             # accepted ballots of the event, see below
election.ballot_box_ballots(election_id)
election.voters_by_channel(election_id)  # {"ONLINE": 2}
election.wait_for_ballot_box_seals()
```

## OVCS interface notes

Every keyword, method and signature above is the release's, so family libraries
import the same names. What differs underneath:

- Stored ballots. OVCS dropped `sequent_backend_cast_vote` (Hasura migration
  `1791308916074`); ballots live in the event's ballot box
  (`ballot_box_ballot`, electoral-log database), which Hasura does not expose and
  administrators cannot list. `stored_ballots()` therefore reads each census
  voter's own `get_voter_cast_votes` (windmill
  `services/ballot_box_reads.rs:219-268`) and returns the accepted (`valid`)
  rows: `ballot_id`, `ballot_id_source`, `status`, `election_id`, `area_id`,
  `voter`. Ballots cast by anyone outside the census are not seen. With
  `receipts_policy` signed by the ballot box the box withholds ballot IDs from
  that list (`ballot_box_reads.rs:190-195`): `ballot_id_source` is then
  `receipt` (the receipt ID this library recorded at cast, in cast order, not an
  independent observation) or `hidden` (no cast of this library to take it from;
  `ballot_id` is None). Otherwise it is `box`. There is no `voting_channel` key.
- Voting channel. `voters_by_channel(election_id)` reads the administrator's
  `getElectionStats` (role `admin-dashboard-view`): distinct voters per channel
  of each voter's latest accepted ballot, counted from the ballot box's own
  column (harvest `routes/election_stats.rs:43-100`, windmill
  `services/cast_votes.rs:351-370`, electoral-log
  `adapters/ballot_box_reads.rs:345-369`). It counts voters, not ballots.
- Voter status. OVCS `GetVoterStatus` names the voter's ballots `cast_votes`;
  `voting.Portal.status()` also returns them as `sequent_backend_cast_vote`.
- Ballot box seals. OVCS seals ballot boxes at close unless the event says
  `presentation.ballot_box_seal_policy = "do-not-seal"`, and refuses a tally
  until every published box's seal is on the board (windmill
  `services/ceremonies/tally_ceremony.rs:394-430`). The council fixture keeps the
  platform default; the tally keywords wait for the seals
  (`wait_for_ballot_box_seals`) and fail on a `failed` seal.
- Fixtures. `fixtures.council_event(url, tag)` is the council event and
  `fixtures.write_census(path, tag, count, external_id)` its census, as in the
  release. The OVCS journeys and development scenarios use
  `fixtures.election_event(url, tag)` with optional `area_specs`, and `write_census(path, voters,
  authorization)` its census.
- step-cli sessions use `client.StepCli()` with `close()`, hard-linked under the
  lane's scratch root as in the release; output and logs are redacted.

## Native tools

`core-tools.txt` lists what `scripts/e2e/build.sh` builds for `lane-core`:
`sequent-core` examples `battery_rules` and `battery_audit_ballot` with features
`default_features,areas`, and `velvet`.

- `battery_rules publish` calls the sequent-core part of windmill's publication
  (`elections_contests_for_area`, `create_ballot_style`) and restates windmill's
  29-byte refusal around the product's `maximum_size_bytes`; the differences are
  listed in `../election/README.md`. Slates are `election_config::slates`.
- `battery_audit_ballot` uses OVCS's Naor-Yung ballots under the wbraid
  encryption context. `keygen` returns an ElGamal pair encoded as the platform
  publishes keys (unpadded base64); `decrypt` opens each ciphertext with the
  private key, independently of the voter's opening; `publish` takes an
  optional `configuration_id`, as windmill sets it from the key ceremony board.

Never log tokens, passwords, CLI configuration or ballot plaintexts. CLI
sessions and the census live in a private temporary directory that the
teardown removes; the Robot output directory is uploaded by CI.
