<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Tally battery

Areas, area tally settings, paper tally sheets, key ceremonies and the tally
configuration, counted with one fixed set of voters (`fixed_intention.resource`)
whose totals are counted by hand in that file.

## lane-core: the release velvet count

`family_count.robot` and `area_settings_count.robot` drive the stock release
`velvet` binary through `VelvetCount.py`. No cargo example is involved. Build it
from `packages/` with the release lock (scripts/e2e/build.sh does this in CI
through `common/core-tools.txt`):

```bash
cd packages && CARGO_TARGET_DIR=<checkout>/.cache/battery-target \
    CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo build --locked -p velvet --bin velvet
```

The binary is found at `$VELVET_BIN`, then `$STEP_E2E_BIN_DIR/velvet`, then
`<checkout>/.cache/battery-target/debug/velvet`. Each case writes velvet's input
tree into a fresh temporary directory, runs
`velvet run main do-tally --config ... --input-dir ... --output-dir ...` with a
300 s timeout, fails with the tail of velvet's output on a non-zero exit, and
reads the result files velvet wrote. A missing or malformed result file fails
the case. Refusal cases expect a non-zero exit and look for the message.

Product functions each counted case goes through:

- every case: `DoTally::exec` in `packages/velvet/src/pipes/do_tally/do_tally.rs`
  and `create_tally` in `packages/velvet/src/pipes/do_tally/tally.rs:429`, then
  `MarkWinners` for the winner;
- area weight: `get_area_weight`,
  `packages/velvet/src/pipes/do_tally/counting_algorithm/utils.rs:241`;
- area tally operation: `get_area_tally_operation`,
  `packages/velvet/src/pipes/do_tally/counting_algorithm/utils.rs:222`; the
  aggregate-results refusals in
  `packages/velvet/src/pipes/do_tally/counting_algorithm/plurality_at_large.rs:156`
  and `.../instant_runoff.rs:768`;
- parent area roll-up: `packages/velvet/src/pipes/do_tally/do_tally.rs:386-447`;
- approved paper counts: `process_tally_sheet`,
  `packages/velvet/src/pipes/do_tally/tally.rs:335`, and the per-channel
  breakdown `save_tally_sheets_breakdown`,
  `packages/velvet/src/pipes/do_tally/do_tally.rs:131`.

Only approved, reviewed sheets are handed to velvet by windmill
(`get_approved_tally_sheets_by_event`,
`packages/windmill/src/postgres/tally_sheet.rs:56`), so the core rows hand velvet
approved sheets only; the review status itself is observed on the stack.

```bash
PYTHONPATH=<robot dir>:<checkout> python3 -m robot --include lane-core scripts/e2e/robot/battery/tally
```

F17 to F20 ("Recorded behaviour: ...") are not counted as coverage; they wait for a product decision:

- Side by side (F17), velvet adds South's paper count Alice 0, Bob 2, Carol 0 to the final instant-runoff round: contest Alice 4, Bob 7, Carol 0.
- Nested (F19), the contest is the same, but the Region roll-up shows only Alice 0, Bob 2, Carol 0. Should it be Alice 4, Bob 7, Carol 0 like the contest, or show no candidate totals as it does without a paper count?

## lane-stack: full elections on the isolated stack

`TallyStack.py` extends `common/BatteryElection.py`: it imports the synthetic
fixture with the case's areas, places each voter in an area, casts encrypted
ballots (ranked ones through `step-cli load encrypt`), enters and reviews paper
counts with `step-cli step tally-sheet create|review` (harvest
`packages/harvest/src/routes/tally_sheets.rs:90,259`), starts key ceremonies
(`create_keys_ceremony`, `packages/windmill/src/services/ceremonies/keys_ceremony.rs:369`)
and tallies (`create_tally_ceremony`,
`packages/windmill/src/services/ceremonies/tally_ceremony.rs:413`). Everything
asserted is read back from Hasura: stored sheets, ceremonies, areas, published
ballot styles, the tally session configuration and the stored results.
Connection settings come only from the environment (`scripts/e2e/journeys/client.py`).

## Evidence

`evidence.json` maps each release/10.1 row of the scopes `area`,
`area.presentation`, `area.annotations`, `keys_ceremony`, `tally_sheet`,
`tally.configuration` and `published_style` to cases; `family.json` describes
the five-setting family (area structure, North area weight, counting algorithm,
paper count status, paper count channel).
