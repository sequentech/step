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

## Running

`lane-core` needs only the `battery_rules` example of sequent-core. Build it
from `packages/` (Cargo reads `packages/.cargo/config.toml` only from there),
with the release lock:

```bash
cd packages && cargo build --locked -p sequent-core --features default_features --example battery_rules
```

`ElectionRules.py` looks for the binary in `$STEP_E2E_BATTERY_RULES`, then
`$STEP_E2E_BIN_DIR/battery_rules`, then
`.cache/battery-target/debug/examples/battery_rules`. Then, from the repository
root:

```bash
python3 -m robot --pythonpath . --include lane-core scripts/e2e/robot/battery/election
```

`lane-stack` suites use `../common/BatteryElection.py` and run on the stack
that `scripts/e2e/run.sh` starts.

## What the runner does

`battery_rules --out FILE COMMAND ...` deserialises its JSON inputs, calls
sequent-core and writes one JSON document to `FILE`. It exits non-zero when it
cannot run. Its standard output and error are product diagnostics and are never
parsed. It holds no selection, publication or slate rule of its own. Every
asserted value comes from one of these release functions:

| Command | Release functions |
| --- | --- |
| `publish DOCUMENT` | `create_ballot_style` (`packages/sequent-core/src/ballot_style.rs:40`), called per election and area as windmill does |
| `interpret STYLE SELECTION` | `encode_plaintext_contest_bigint` and `decode_plaintext_contest_bigint` (`ballot_codec/bigint.rs:112,135`, which run `services/error_checker.rs:72` `check_contest`); `check_voting_not_allowed_next_util` and `check_voting_error_dialog_util` (`util/voting_screen.rs:19,142`); `encrypt_decoded_contest` or `encrypt_decoded_multi_contest` (`encrypt.rs:467,439`) |
| `apply-slate STYLE SLATE SELECTION` | `ballot_style_slates` (`slates/mod.rs:216`) and `apply_slate` (`slates/selection.rs:53`) |

The runner itself only matches records by id: it groups contests by election
and area for `publish`, and finds a selection's contest in the ballot style. A
screen rule is reported as `false` until every contest of the ballot has a
decoded selection, as the portal requires.

## Reading the cases

Expected values are literal in each case. The fixture's contest hides strict
policies (blank votes not allowed, over-voting disabled, undervote alerts), so
selection cases first set every policy they rely on
(`election.resource`). Publication cases are a publication contract: they show
that a setting reaches the ballot voters download, not what the portal shows.
Stack read-back cases are a persistence contract.
