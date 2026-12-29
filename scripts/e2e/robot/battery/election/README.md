<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Election, slate and contest settings

Robot cases for the OVCS rows of the field index in the scopes `election*`,
`slate` and `contest*`, including the OVCS-only `election.presentation.timezone`,
`election.presentation.planned_voting_close` and
`contest.presentation.candidates_layout`. `evidence.json` maps each row and
value to its cases.

The same suites serve OVCS and release 10.1. A case only one product supports
carries `product:ovcs` or `product:release-10.1` (`import_check_stack.robot` is
OVCS only), and `ElectionStack` branches on the product where the refusal
wording or the published fields differ. A configuration of `stack-events.json`
may add product-only settings under `products.<product>`.

| Suite | Lane | What it shows |
| --- | --- | --- |
| `contest_selection_rules.robot` | `lane-core` | Over-, under-, blank and invalid vote policies on a voter's marks |
| `contest_marks_rules.robot` | `lane-core` | Mark limits, rankings, per-type limits, write-ins, cumulative points |
| `contest_publication.robot` | `lane-core` | Contest settings carried to the published ballot, and refusals |
| `election_publication.robot` | `lane-core` | Election settings carried to the published ballot, decline and blank ballot policies |
| `slates.robot` | `lane-core` | Slate configuration checks and choosing a slate |
| `election_stack.robot` | `lane-stack` | Stored election settings, visibility by permission label, tally permission, opening and closing, republishing, voting start time zone |
| `contest_stack.robot` | `lane-stack` | Stored contest settings, winners and mark limits in the tally |
| `import_check_stack.robot` | `lane-stack` | Values the OVCS import check refuses before any import task |
| `publication_stack.robot` | `lane-stack` | Settings read back from the published ballot style |
| `tally_results_database_stack.robot` | `lane-stack` | Columns carried into the tally results database |
| `enum_schema.robot` | `lane-core` | The committed Rust enum schema the coverage gate's variant check reads is what sequent-core's types give (`battery_enum_schema` example) |

## Running

`lane-core` needs only the `battery_rules` and `battery_enum_schema` examples of sequent-core. Build them
from `packages/` (Cargo reads `packages/.cargo/config.toml` only from there),
with the lock file:

```bash
cd packages && cargo build --locked -p sequent-core --features default_features --example battery_rules --example battery_enum_schema
```

`ElectionRules` (step-robot) looks for the binary in `$STEP_E2E_BATTERY_RULES`, then
`$STEP_E2E_BIN_DIR/battery_rules`, then
`.cache/battery-target/debug/examples/battery_rules`. Then, from the repository
root:

```bash
packages/rust-local-target/debug/step-robot --include lane-core scripts/e2e/robot/battery/election
```

`lane-stack` suites use `BatteryElection` and run on the stack
that `scripts/e2e/run.sh` starts.

## What the runner does

`battery_rules --out FILE COMMAND ...` deserialises its JSON inputs, calls
sequent-core and writes one JSON document to `FILE`. It exits non-zero when it
cannot run. Its standard output and error are product diagnostics and are never
parsed. It holds no selection or slate rule of its own. Publication runs the
sequent-core part of windmill's publication; the rest is restated, as listed
below the table. Every other asserted value comes from one of these OVCS
sequent-core functions:

| Command | sequent-core functions |
| --- | --- |
| `publish DOCUMENT` | `elections_contests_for_area` and `create_ballot_style` (`packages/sequent-core/src/ballot_style.rs:58`), once per area and election, as windmill `ballot_styles/ballot_style.rs` `create_ballot_style_postgres` calls them; then `BallotChoices::maximum_size_bytes` against `MAX_SIZE_BYTES` (`ballot_codec/multi_ballot.rs`) for packed ballots |
| `interpret STYLE SELECTION` | `encode_plaintext_contest_bigint` and `decode_plaintext_contest_bigint` (`ballot_codec/bigint.rs:112,135`, which run `services/error_checker.rs:72` `check_contest`); `check_voting_not_allowed_next_util` and `check_voting_error_dialog_util` (`util/voting_screen.rs:19,142`); `encrypt_decoded_contest` or `encrypt_decoded_multi_contest` (`encrypt.rs:468,440`) |
| `apply-slate STYLE SLATE SELECTION` | `ballot_style_slates` (`election_config/slates/mod.rs:199`) and `apply_slate` (`election_config/slates/selection.rs:53`) |

What `publish` restates rather than calls, and how it differs from windmill's
`create_ballot_style_postgres`, which a sequent-core example cannot reach:

- The size-limit refusal: the comparison and its message are copied from
  windmill; the byte count is the product's own `maximum_size_bytes`.
- Contest order and candidate filtering: windmill passes the area's contests in
  hash-set order and pre-filters candidates; the tool sorts by id. Neither
  changes the style: `create_ballot_style` sorts contests by id and keeps each
  contest's own candidates (`ballot_style.rs:75-80,121-135`).
- Keys and dates: the tool publishes the demo key (`DEMO_PUBLIC_KEY` or the
  default), default election dates, no ballot box key, no credential issuer and
  no `configuration_id`; windmill takes them from the key ceremony, scheduled
  events and the DKG board. No rule these suites assert reads them.
- Elections: all elections of the document, where windmill takes those of the
  ballot publication.

The runner itself only matches records by id: it groups contests by election
and area for `publish`, and finds a selection's contest in the ballot style. A
screen rule is reported as `false` until every contest of the ballot has a
decoded selection, as the portal requires.

`publish` is not windmill's publication service. Windmill
(`packages/windmill/src/services/ballot_styles/ballot_style.rs`) also does the
following, and lane-core does none of it:

- it adds the contests of ancestor areas;
- it passes only the candidates of the style's contests;
- it refuses a multi-contest ballot over `BallotChoices::MAX_SIZE_BYTES`;
- it runs `validate_elections_slates` over every published election;
- it strips datafix annotations from the event.

Lane-core cases therefore name the ballot style builder, not
publication. Refusals and acceptances by the publication service are shown
only by the `lane-stack` cases.

## Reading the cases

Expected values are literal in each case. The fixture's contest hides strict
policies (blank votes not allowed, over-voting disabled, undervote alerts), so
selection cases first set every policy they rely on (`election.resource`).

Every selection case also checks that the decoded marks are the marks the case
gave. The portal refuses a ballot whose marks change in encoding. The check
follows the normalisation (`util/normalize_vote.rs:14,84`): the
explicit invalid option is left out, and any plurality mark counts as a first
choice.

Cases in `contest_publication.robot`, `election_publication.robot` and
`slates.robot` are a `create_ballot_style` contract. They show that the builder
carries a setting into the ballot style, not what the portal shows. Stack
read-back cases are a persistence contract.

On OVCS an import is refused at one of two stages. Harvest first runs the
shared sequent-core check (`election_config/validate.rs:153`, through windmill
`check_bundle`) and answers "Error checking import: The election event bundle
cannot be imported" with one `error: <path>: <reason>` line per problem, where
the path names the file as authored. Values the check does not cover reach the
import task; step-cli then reports only a failed task, and the case reads the
task log, `Error processing election event document: ...` with the full cause
chain (windmill `tasks/import_election_event.rs:252-253`,
`services/import/import_election_event.rs:2994`). The ballot style builder
keeps an unlisted `collapsible_lists` text and drops an unknown tie-breaking
policy, but the import check refuses both on the stack.

The time zone cases call the `manage_election_dates` action without a zone and
read the stored scheduled event: windmill uses the election's zone when the
event configures it, or the event's primary zone if the election has none
(`services/election_dates.rs:527-531`, sequent-core `time_zones.rs:32-47`).
An explicit zone outside the list fails at import, before scheduling. The
database trigger `validate_election_timezone` rejects Europe/Paris for an
event that offers only Asia/Kolkata and Asia/Dubai.
`planned_voting_close` and `candidates_layout` are read only by the voting
portal, so this directory covers their publication; how the portal shows them
needs browser cases.

The slate `alias`, `description` and `external_id` cases are release 10.1 only
(`product:release-10.1`): an OVCS slate has only `id`, `name` and `members` and
refuses other fields (sequent-core `election_config/slates/mod.rs`,
`deny_unknown_fields`). The
read-back cases of settings no OVCS code decides with (`election.is_kiosk`,
`spoil_ballot_option`, `is_consolidated_ballot_encoding`, `contest.is_active`,
`is_encrypted`, `conditions`, and the presentation keys `is_grace_priod`,
`manual_start_voting_period`, `tally`, `init_report` and
`initialization_report_generated`) are storage contracts. Each has an
unsupported-behaviour record with its reader search, and where cheap an
ignored-path case showing the behaviour does not change.
`tally_results_database_stack.robot` shows the columns the tally copies into its
results database (`tally_results_database_rows` in `ElectionStack`), also a
storage contract. The election column `initialization_report_generated` does
decide: import resets it to false (windmill
`services/import/import_election_event.rs:1884`), and an initialization report
sets it. Harvest returns
election status refusals as plain text that does not reach the client, so those
cases assert the refusal and the unchanged stored status.
