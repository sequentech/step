<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Tally battery

Areas, area tally settings, paper tally sheets, key ceremonies and the tally
configuration, counted with one fixed set of voters (`fixed_intention.resource`)
whose totals are counted by hand in that file.

## lane-core: the OVCS velvet count

`family_count.robot` and `area_settings_count.robot` drive the stock OVCS
`velvet` binary through the `VelvetCount` library. No cargo example is involved. Build it
from `packages/` with the checkout's lock (scripts/e2e/build.sh does this in CI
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
  and `create_tally` in `packages/velvet/src/pipes/do_tally/tally.rs:379`, then
  `MarkWinners` for the winner;
- area weight: `get_area_weight`,
  `packages/velvet/src/pipes/do_tally/counting_algorithm/utils.rs:227`;
- area tally operation: `get_area_tally_operation`,
  `packages/velvet/src/pipes/do_tally/counting_algorithm/utils.rs:208`; the
  aggregate-results refusals in
  `packages/velvet/src/pipes/do_tally/counting_algorithm/plurality_at_large.rs:134-138`
  and `.../instant_runoff.rs:772-776`;
- parent area roll-up: `packages/velvet/src/pipes/do_tally/do_tally.rs:391-512`;
- approved paper counts: `process_tally_sheet`,
  `packages/velvet/src/pipes/do_tally/tally.rs:285`, and the per-channel
  breakdown `save_tally_sheets_breakdown`,
  `packages/velvet/src/pipes/do_tally/do_tally.rs:116`.

Only approved, reviewed sheets are handed to velvet by windmill
(`get_approved_tally_sheets_by_event`,
`packages/windmill/src/postgres/tally_sheet.rs:56-74`), so the core rows hand velvet
approved sheets only; the review status itself is observed on the stack.

```bash
packages/rust-local-target/debug/step-robot --include lane-core scripts/e2e/robot/battery/tally
```

F17 to F20 ("Recorded behaviour: ...") are not counted as coverage; they wait for a product decision:

- Side by side (F17), velvet adds South's paper count Alice 0, Bob 2, Carol 0 to the final instant-runoff round: contest Alice 4, Bob 7, Carol 0.
- Nested (F19), the contest is the same, but the Region roll-up shows only Alice 0, Bob 2, Carol 0. Should it be Alice 4, Bob 7, Carol 0 like the contest, or show no candidate totals as it does without a paper count?

## lane-stack: full elections on the isolated stack

`TallyStack` builds on `BatteryElection`: it imports the synthetic
fixture with the case's areas, places each voter in an area, casts encrypted
ballots (ranked ones through `step-cli load encrypt`), enters and reviews paper
counts with `step-cli step tally-sheet create|review` (harvest
`packages/harvest/src/routes/tally_sheets.rs:93,268`), starts key ceremonies
(`create_keys_ceremony`, `packages/windmill/src/services/ceremonies/keys_ceremony.rs:538-547`)
and tallies (`create_tally_ceremony`,
`packages/windmill/src/services/ceremonies/tally_ceremony.rs:490-596`). Everything
asserted is read back from Hasura: stored sheets, ceremonies, areas, published
ballot styles, the tally session configuration and the stored results.
Connection settings come only from the environment (step-robot's `libraries/journeys/client.rs`).

### Service-level family rows, counted by hand

North: Alice, Alice, Alice, Bob. South: Alice, Bob, Bob, Carol then Bob, Carol then Bob.
South's paper count: Alice 0, Bob 2, Carol 0. Plurality counts first preferences only.
North's ballots count three times when its weight is 3. Instant runoff first round with weight 1:
Alice 4, Bob 3, Carol 2; Carol is eliminated and both her ballots go to Bob: Alice 4, Bob 5.
With weight 3 Alice has 10 of 17 first preferences and wins outright: Alice 10, Bob 5, Carol 2.
Only an approved count is added (to South). Region has no voters, so its own stored result is
zero, or no candidate totals under instant runoff, whose areas skip candidate results by default
but still store their own area result with the ballots they counted (North 4, South 5); North's
weight multiplies its votes, not its ballots, so North stores 4 valid ballots at weight 3 too.

| Row | Areas | North weight | Method | Paper count | Contest | Winner | South alone | Region alone |
|---|---|---|---|---|---|---|---|---|
| S1 | side by side | 1 | plurality | pending PAPER | A4 B3 C2 | Alice | A1 B2 C2 | none |
| S2 | side by side | 1 | plurality | approved PAPER | A4 B5 C2 | Bob | A1 B4 C2 | none |
| S3 | inside Region | 1 | plurality | pending PAPER | A4 B3 C2 | Alice | A1 B2 C2 | A0 B0 C0 |
| S4 | inside Region | 1 | plurality | approved PAPER | A4 B5 C2 | Bob | A1 B4 C2 | A0 B0 C0 |
| S5 | side by side | 3 | plurality | approved POSTAL | A10 B7 C2 | Alice | A1 B4 C2 | none |
| S6 | side by side | 1 | instant runoff | pending PAPER | A4 B5 C0 | Bob | no candidate totals, 5 valid ballots | none |
| S7 | side by side | 1 | plurality | disapproved PAPER | A4 B3 C2 | Alice | A1 B2 C2 | none |
| S8 | side by side | 3 | plurality | approved PAPER | A10 B7 C2 | Alice | A1 B4 C2 | none |
| S9 | inside Region | 3 | instant runoff | pending POSTAL | A10 B5 C2 | Alice | no candidate totals, 5 valid ballots | no candidate totals |
| S10 | inside Region | 1 | plurality | approved POSTAL | A4 B5 C2 | Bob | A1 B4 C2 | A0 B0 C0 |
| S11 | side by side | 1 | instant runoff | none | A4 B5 C0 | Bob | no candidate totals, 5 valid ballots | none |
| S12 | side by side | 1 | plurality | approved IN_PERSON | A4 B5 C2 | Bob | A1 B4 C2 | none |

`family.json` `pair_layers` lists, for every pair of factor levels, the service rows (S) and core
rows (F) holding it. 39 of the 40 pairs are held by a service row. The 40th, instant runoff with
an approved paper count, is held only by the open rules F17 to F20.

### OVCS-only and OVCS-changed cases

- `tally_configuration_stack.robot`: the session takes the event's encryption, decoded-ballot,
  delegation, weighting and batch anonymity policies over the request
  (`packages/windmill/src/services/ceremonies/tally_ceremony.rs:557-561,591-596`); voter weights come
  from the census column `vote-weight` and count each ballot that many times under
  voters-weighted-voting, and not at all otherwise; `allow_tally` allowed against disallowed. OVCS
  records no `vote_weight_batches` (`packages/sequent-core/src/types/hasura/core.rs:655-663`), so the
  release's cases for it are removed. `consolidated_report_policy` and `report_content_template_id`
  are stored on the session and read back, and nothing in OVCS reads them: their evidence is
  storage plus an unsupported-behaviour record with the reader search.
- `batch_anonymity_stack.robot`: under warn an area of four voters is counted; under refuse it holds
  the tally without results, and areas of five voters are counted.
- `area_operations_stack.robot`: an area's tally operation overriding its algorithm's default.
- `counting_algorithms_stack.robot`: one complete election per counting algorithm that sequent-core's
  `CountingAlgType` declares and velvet does not count (the borda variants, pairwise-beta, the desborda
  variants, cumulative). Import, publication and voting accept each, so the case asserts what happens:
  the tally is held, its log names `TallyTypeNotImplemented` and the algorithm, and no results are
  stored. Each is a `refused-level` of `contest.counting_algorithm`.
- `sheet_import_stack.robot`: the canonical CSV import preview resolves areas by name and bounds a
  cumulative contest's marks by `cumulative_number_of_checkboxes`.
- `ceremony_stack.robot`: native trustees; the automated policy completes and allows publication,
  the manual policy waits for custody proofs and publication is refused meanwhile.
- `areas_stack.robot`: the published ballot box key (checked by an RFC 8410 key-id oracle in
  `TallyStack`) and the absent voter credential issuer, which needs an HSM the stack lacks.
- Stack tallies wait for the ballot box seals first when the event seals at close
  (`BatteryElection`'s `wait_for_ballot_box_seals`).

### Cross-background scenario and its replay

`background_stack.robot` is a non-interference check: one full election whose North and South areas carry a seeded
background of five persisted area settings (chosen in `TallyStack`): type, description, labels,
early voting, and the area tally operation left out or set to its plurality default. The votes and
the expected tally (contest Alice 4, Bob 3, Carol 2; North Alice 3, Bob 1; South Alice 1, Bob 2,
Carol 2) are written in the suite and do not depend on the seed. The seed is the Robot variable
`BACKGROUND_SEED`, default 1; the log prints the chosen background and the replay command:

```bash
step-robot --variable BACKGROUND_SEED:<seed> \
    --test 'A seeded background of five area settings leaves the mayoral tally unchanged' \
    scripts/e2e/robot/battery/tally/background_stack.robot
```

run with the stack environment that `scripts/e2e/run.sh` exports, or
`scripts/e2e/run-battery.sh --lanes stack --paths tally --seed <seed>`.

### Review dispositions

- Instant-runoff areas with no candidate totals (F13 to F16, S6, S9, S11) are observed behaviour whose
  expected value comes from the documented default: an instant-runoff area left unset uses
  skip-candidate-results (docs/docusaurus/docs/07-developers/07-velvet/03-tally.md:150-151,161). F17 to
  F20, an instant-runoff tally with an approved paper count, stay open rules.
- The seeded background is a non-interference check, not an effect test: it reads the five settings
  back from the stored areas and shows they do not change a plurality count. A local run defaults to seed 1,
  one level of each setting. Its evidence entries are read-back.
- Area weight on the stack has its single-setting control: S8 against S2 (weight 3 against 1, same
  approved PAPER count). The areas-weighted policy is read back only; the tally reads the weight.
- S10 against S4 changes only the channel (POSTAL against PAPER): the stored sheet's channel differs and
  the stored totals do not. The channel's effect on velvet's participation by channel is in lane-core.
- Every stack family row asserts the contest, the winner, South's and North's own stored results, and
  either Region's own stored result or that no area other than North and South stores results.

## Evidence

`evidence.json` maps each OVCS row of the scopes `area`,
`area.presentation`, `area.annotations`, `keys_ceremony`, `tally_sheet`,
`tally.configuration` and `published_style` to cases; `family.json` describes
the five-setting family (area structure, North area weight, counting algorithm,
paper count status, paper count channel).

## Random elections

`random_elections.robot` (lane-core) and `random_election_stack.robot` (lane-stack)
draw whole elections from seeds (step-robot's `libraries/random_election/`) and
compare the product's count with a reference count written from the product's
rules. See "Random elections" in the battery run guide
(`docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-battery-run.md`).

- `random-seeds.json` (version 2) holds the number of fixed seeds and three lists
  of pinned elections, each `{"seed", "election", "note"}` where `election` names
  a file of `random-elections/`: `pinned` and `regression` run in the core lane
  with the fixed seeds, `stack` in the stack lane beside the run's seed. A pinned
  election is the JSON the generator drew, so a later change to the generator
  does not change what it checks. Draw one with
  `step-robot random-elections draw --seed N [--product P] [--stack]` and add its
  `.license` file.
- `random-fingerprints.json` records, per product, a digest of each fixed seed's
  election. The core case fails, naming the seeds, when the generator draws
  another election for one; after a deliberate change to the generator run
  `step-robot random-elections fingerprints --write`.
- An election can have one area, or a parent region with two or three weighted
  children and sometimes an area beside it; contests counted by different
  algorithms; a plurality contest with a write-in line; ranked ballots that rank
  more candidates than the contest allows.
- The core lane hands velvet each ballot's plaintext integer (`ballots.csv`, as
  windmill writes it after decryption), so velvet's own decode stage runs. It
  also checks the winning positions and the percentages velvet publishes against
  the result's figures. Each area's census is velvet's input: only the sums
  velvet makes of it (the contest and a parent's aggregate) are its own.
- The stack lane enters every paper count of the election through harvest,
  approved or not, and checks every area's stored result, parents included
  (windmill stores each area's own ballots, not its children's aggregate), and
  the instant-runoff rounds windmill stores with the contest.
- Ties are checked exactly. A contest whose last round is a full tie must publish the round's
  winner, the candidate the recorded lot drew, or, left to an external procedure, no winner and a
  pending tie. A tie for the last seats of a count (plurality, an area, an aggregate) must elect
  the candidates above it plus one distinct drawn tied candidate per seat left, or leave those
  seats empty and pending. The core lane gives velvet a lot seed derived from the election's seed
  (do-tally's `lot_seed`); both lanes redo every recorded draw from its seed with the harness's own
  implementation of velvet's lot procedure (`libraries/random_election/lot.rs`). Each recorded
  draw must be a draw of the reference's tie: the contest's scope, the round (none for a tie for
  the last seats), the tied candidates' votes, the sorted tied candidates (those the earlier draws
  of the tie left), the seats and the seat it fills, and no draw at all where the contest leaves
  the tie to an external procedure. Ties of no votes (a contest nobody voted in) are ties like any
  other. The stack lane settles a contest's tie by lot where an external procedure would pause the
  tally, and checks that every lot of a tally run is drawn from the one seed its results event
  records (`annotations.lot`). A draw recorded as carried from an earlier run must name a seed
  and results event the case saw that run draw from: none in the core lane and in a tally
  session's first run, the first run's in the tie-break case's rerun. The record under test names
  its own origin, so a draw that seed makes would otherwise pass as carried however it came about.
- The stack's tie-break case runs the pinned `random-elections/stack-external-and-lot-ties.json`
  as its contests leave their ties: Mayor ties Ada and Bo under an external procedure (City ties
  them too, Harbour ties all three), Council ties Di and Ed under a lot (Harbour ties all three).
  The tally pauses; the case resolves Mayor's tie for Bo through
  `step-cli step submit-tally-resolution` (the admin portal's `submit_tally_resolution` action),
  and the rerun must store new results that elect Bo by the resolution in Mayor and in City (the
  same tie), keep Harbour's three-way tie pending, keep the candidates the first run's lot drew for
  Council (each draw carried from the first run's seed and results event) and draw from a fresh
  seed of its own.
- The stack's two-seat case runs the pinned `random-elections/stack-external-tie-two-seats.json`:
  Board ties Ada, Bo and Cy for two seats under an external procedure, and windmill keeps one
  tie-break record per seat. The case gives the first seat to Ada and, once the rerun waits for
  the seat Bo and Cy tie for, the second to Bo; the rerun elects Ada and Bo. It then revises the
  first seat for Cy by naming its record (`step-cli step submit-tally-resolution
  --resolution-id`): the first record must give the seat to Cy, and the changed decision sets the
  second seat's record aside (status `superseded`: kept for the audit trail, never applied). The
  rerun waits for the seat Ada and Bo now tie for in a new record. While it waits, the case
  revises the first seat back for Ada: the waiting record is set aside as well, and the rerun must
  wait for the seat Bo and Cy tie for in another new record, neither reusing the waiting one nor
  applying the set-aside decision for Bo. Giving that seat to Cy elects Ada and Cy. At every stop
  the case checks the session's records (as many as expected, each with its tied candidates, the
  candidate given and its status) and compares the stored results with the reference count as
  the other cases do (`check::differences`, one stored row per area, the run's lot record), the
  tie filled by the seats decided so far and still waiting while a seat is left.
- A revision sets aside every later tie-break record of its contest, decided or waiting, even
  one the latest results would not need: the stored results do not say which decisions a count
  applied, so the tie lineage is not known when the revision is submitted. With the same ballots
  every live record is one the latest results apply, so this only matters for records left from
  before records were set aside. The admin portal lists the earlier seats as revisable while a
  later seat waits and warns how many later records a revision sets aside; each set-aside is in
  the electoral log (`TallyTieResolutionsSuperseded`). See `do_tally` in the velvet pipes
  documentation.
