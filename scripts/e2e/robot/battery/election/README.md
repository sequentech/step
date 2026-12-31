<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Election, slate and contest settings

Robot cases for the release/10.1 rows of the field index in the scopes
`election*`, `slate` and `contest*`. `evidence.json` maps each row and value to
its cases.

| Suite | Lane | What it shows |
| --- | --- | --- |
| `contest_selection_rules.robot` | `lane-core` | Over-, under-, blank and invalid vote policies on a voter's marks |
| `contest_marks_rules.robot` | `lane-core` | Mark limits, rankings, per-type limits, write-ins, cumulative points |
| `contest_publication.robot` | `lane-core` | Contest settings carried to the published ballot, and refusals |
| `election_publication.robot` | `lane-core` | Election settings carried to the published ballot, decline and blank ballot policies |
| `slates.robot` | `lane-core` | Slate configuration checks and choosing a slate |
| `election_stack.robot` | `lane-stack` | Stored election settings, tally permission, opening and closing, republishing |
| `contest_stack.robot` | `lane-stack` | Stored contest settings, winners and mark limits in the tally |
| `enum_schema.robot` | `lane-core` | The committed Rust enum schema the coverage gate's variant check reads is what sequent-core's types give (`battery_enum_schema` example) |

## Running

`lane-core` needs only the `battery_rules` and `battery_enum_schema` examples of sequent-core. Build them
from `packages/` (Cargo reads `packages/.cargo/config.toml` only from there),
with the release lock:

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
parsed. It holds no selection, publication or slate rule of its own. Every
asserted value comes from one of these release functions:

| Command | Release functions |
| --- | --- |
| `publish DOCUMENT` | `create_ballot_style` (`packages/sequent-core/src/ballot_style.rs:40`), once per election and area that has contests linked to it directly |
| `interpret STYLE SELECTION` | `encode_plaintext_contest_bigint` and `decode_plaintext_contest_bigint` (`ballot_codec/bigint.rs:112,135`, which run `services/error_checker.rs:72` `check_contest`); `check_voting_not_allowed_next_util` and `check_voting_error_dialog_util` (`util/voting_screen.rs:19,142`); `encrypt_decoded_contest` or `encrypt_decoded_multi_contest` (`encrypt.rs:467,439`) |
| `apply-slate STYLE SLATE SELECTION` | `ballot_style_slates` (`slates/mod.rs:216`) and `apply_slate` (`slates/selection.rs:53`) |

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

Lane-core cases therefore name the release ballot style builder, not
publication. Refusals and acceptances by the publication service are shown
only by the `lane-stack` cases.

## Reading the cases

Expected values are literal in each case. The fixture's contest hides strict
policies (blank votes not allowed, over-voting disabled, undervote alerts), so
selection cases first set every policy they rely on (`election.resource`).

Every selection case also checks that the decoded marks are the marks the case
gave. The portal refuses a ballot whose marks change in encoding. The check
follows the release normalisation (`util/normalize_vote.rs:14,83`): the
explicit invalid option is left out, and any plurality mark counts as a first
choice.

Cases in `contest_publication.robot`, `election_publication.robot` and
`slates.robot` are a `create_ballot_style` contract. They show that the builder
carries a setting into the ballot style, not what the portal shows. Stack
read-back cases are a persistence contract.

On the stack, step-cli reports a refused import only as a failed task, so
refusal reasons are read from the failed import task's log. Harvest returns
election status refusals as plain text that does not reach the client, so those
cases assert the refusal and the unchanged stored status.
