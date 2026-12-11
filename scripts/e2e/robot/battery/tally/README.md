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
  and `create_tally` in `packages/velvet/src/pipes/do_tally/tally.rs:465`, then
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

### Service-level family rows, counted by hand

North: Alice, Alice, Alice, Bob. South: Alice, Bob, Bob, Carol then Bob, Carol then Bob.
South's paper count: Alice 0, Bob 2, Carol 0. Plurality counts first preferences only.
North's ballots count three times when its weight is 3. Instant runoff first round with weight 1:
Alice 4, Bob 3, Carol 2; Carol is eliminated and both her ballots go to Bob: Alice 4, Bob 5.
With weight 3 Alice has 10 of 17 first preferences and wins outright: Alice 10, Bob 5, Carol 2.
Only an approved count is added (to South). Region has no voters, so its own stored result is
zero, or no candidate totals under instant runoff, whose areas skip candidate results by default.

| Row | Areas | North weight | Method | Paper count | Contest | Winner | South alone | Region alone |
|---|---|---|---|---|---|---|---|---|
| S1 | side by side | 1 | plurality | pending PAPER | A4 B3 C2 | Alice | A1 B2 C2 | none |
| S2 | side by side | 1 | plurality | approved PAPER | A4 B5 C2 | Bob | A1 B4 C2 | none |
| S3 | inside Region | 1 | plurality | pending PAPER | A4 B3 C2 | Alice | A1 B2 C2 | A0 B0 C0 |
| S4 | inside Region | 1 | plurality | approved PAPER | A4 B5 C2 | Bob | A1 B4 C2 | A0 B0 C0 |
| S5 | side by side | 3 | plurality | approved POSTAL | A10 B7 C2 | Alice | A1 B4 C2 | none |
| S6 | side by side | 1 | instant runoff | pending PAPER | A4 B5 C0 | Bob | not checked | none |
| S7 | side by side | 1 | plurality | disapproved PAPER | A4 B3 C2 | Alice | A1 B2 C2 | none |
| S8 | side by side | 3 | plurality | approved PAPER | A10 B7 C2 | Alice | A1 B4 C2 | none |
| S9 | inside Region | 3 | instant runoff | pending POSTAL | A10 B5 C2 | Alice | not checked | no candidate totals |
| S10 | inside Region | 1 | plurality | approved POSTAL | A4 B5 C2 | Bob | A1 B4 C2 | A0 B0 C0 |

`family.json` `pair_layers` lists, for every pair of factor levels, the service rows (S) and core
rows (F) holding it. 39 of the 40 pairs are held by a service row. The 40th, instant runoff with
an approved paper count, is held only by the open rules F17 to F20.

## Evidence

`evidence.json` maps each release/10.1 row of the scopes `area`,
`area.presentation`, `area.annotations`, `keys_ceremony`, `tally_sheet`,
`tally.configuration` and `published_style` to cases; `family.json` describes
the five-setting family (area structure, North area weight, counting algorithm,
paper count status, paper count channel).
