---
title: Running the election configuration battery
---

<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

The configuration battery runs OVCS elections with many configurations and checks what voters,
services and tallies actually do. The [test plan](./election-configuration-batteries.md) explains what
counts as a test. The [field index](./election-configuration-fields.md) is the list every run is
measured against.

## Read one case first

In `portal/cast-dialogs.robot`, PC-05 gives a voter two seats to fill. The voter picks Alice
and leaves one seat unfilled. The portal permits that choice without an extra confirmation.
The voter reviews the selection, challenges one encrypted ballot and casts a fresh ballot.
The opening must identify Alice, only one ballot may reach the box and the tally must give
Alice one vote, Bob zero and Carol zero.

```sh
scripts/e2e/run-battery.sh --lanes browser --nightly --paths portal/cast-dialogs.robot --test 'PC-05 *'
```

Four families change five properties at a time. Each row gives the expected outcome before the
test runs. The seeded cases change additional settings while keeping that expectation fixed.

| Family | Properties that vary together | What the test checks |
| --- | --- | --- |
| Access | Revote limit, online channel, grace period, voting end, initialization report | Whether voting may open or a new ballot can replace an earlier one |
| Ballot | Blank vote, invalid vote, whole blank ballot, decline to vote, encryption layout | Refusal or acceptance, decoded choices and tally |
| Review | Selection limit, unfilled seats, confirmation, audit control, candidate order | Visible controls, review, opening and fresh cast |
| Tally | Area hierarchy, area weight, algorithm, sheet approval, paper or postal channel | Area totals, transfers and winner |

Read the coverage report alongside a green run. It separates observed behaviour from settings
whose only public contract is storage and from objects checked through their children.
The four instant-runoff examples with approved sheets record current behaviour while the
expected rule is unsettled. They cannot establish that a particular policy is correct.

The coverage gate also checks the field index's levels against the Rust enums: the committed JSON
Schema of sequent-core's configuration types (`scripts/e2e/robot/battery/coverage/rust-enums/`,
written by the `battery_enum_schema` example and kept current by a core-lane case) gives each
enum's serialized variants. A variant without a documented level or an `unreachable` record, or a
level that names no variant, fails every mode, the dry run included. `enum-variants.json` gives the
state of each variant for each row that maps to the enum (runtime, refused, unreachable,
admin-only, storage-only or missing), and
`coverage.md` lists the levels covered only through the admin form or only by a storage read-back.
The coverage README (`scripts/e2e/robot/battery/coverage/README.md`) describes both.

## Tally cases with a separate product dependency

Two stack cases exercise a saved draw and a later revision to the first of two tied
seats. Their expected results depend on [Step #5128](https://github.com/sequentech/step/pull/5128).
The product change is under review in [Meta #16185](https://github.com/sequentech/meta/issues/16185).
It includes a migration and open policy questions about how a tied seat is resolved.
The battery keeps its original expectations. A dry run proves only that both cases
are selected and their keywords resolve.

To check selection, run this from the checkout root.

```bash
STEP_E2E_CREDENTIAL_ISSUER=test scripts/e2e/run.sh --suite battery --lanes stack --nightly --dry-run-only \
  --paths tally/random_election_stack.robot \
  --test "The stack keeps a lot's draw*" --test "The stack revises the first seat*"
```

To verify the results, use an isolated checkout with the matching reviewed product
change and the battery together. Rebuild the binaries and images from that tree,
then repeat the command without `--dry-run-only` on a fresh disposable stack.
Keep the product revision, battery revision and the two case results with the run.
Do not reuse a shared database for the draft migration.

## Other product prerequisites

The battery does not change deployed cache defaults or add flags to Step CLI.
Use a build with voter import `--timeout-seconds` and duplicate votes
`--ballot-id`, `--username-prefix` and `--offset` for the large plurality
benchmarks. Check those commands with `--help` before running the benchmarks.
The shipped JWKS cache lifetime and the standalone deployment guide use
`max-age=30`. The Rust `harness_stack` tests still expect `max-age=1`. This
product dependency makes the full adapter test command and the battery's
`checks` job fail until the policy is reviewed. A successful dry run only
checks selection and keyword resolution.

The OVCS expectations also cover `allowed-with-exclusive-explicit`, the original
cause of an import rejection, UUID tally-sheet arguments and public language
choices after login with no eligible ballot. They require the corresponding
product support. The enum schema check compares the actual compiled policy
variants with the committed expectations. A missing variant is a failed
dependency check. Keep its failure visible until the product decision is made.

## Rust runner

[robot-rust v0.1.0](https://github.com/Findeton/robot-rust/tree/v0.1.0) provides the parser,
execution engine, native keyword API, XML output and Playwright client. Step supplies the
keyword implementations, signature catalogue, portal sessions, lane guard, harness tools
and Election Test Explorer integration in `packages/step-robot`. Both products use the
same exact version and Git revision in the adapter's own Cargo manifest and lockfile.
Normal product builds do not need to fetch the runner.

The public runner is pinned to [`5c4eaec9af7140b4089bbe83682ed55d9bbc79b7`](https://github.com/Findeton/robot-rust/commit/5c4eaec9af7140b4089bbe83682ed55d9bbc79b7).
Cargo fetches it over HTTPS without a GitHub login or a runner secret. From the checkout
root with the pinned Rust toolchain, run the following commands. The suite script
builds the adapter automatically. This focused test target checks the harness and CI
configuration. Omit `--test harness_tools` for the full adapter suite, including the
JWKS checks described above.

```bash
cargo test --locked --manifest-path packages/step-robot/Cargo.toml --target-dir packages/rust-local-target --test harness_tools
scripts/e2e/run.sh --suite battery --dry-run-only --nightly
```

The Docker build fetches the locked sources on the host into
`.cache/robot-election/runner-cargo`. The container compiles with `--frozen` and a read-only
checkout. CI fetches the locked sources before the frozen build. To upgrade, use the
same reviewed version and full commit ID on both products, regenerate the adapter lockfile,
then repeat the tests and dry runs.

## Lanes

Every case carries exactly one lane tag and one `layer:` tag. Every lane runs with **step-robot**
(`packages/step-robot`): it reads the `.robot` and `.resource` files and implements Robot
Framework's execution rules and the battery's keyword libraries in Rust. No lane needs Robot
Framework or Python. The browser lane's keywords drive headless Chromium through the shared
Playwright client. The `portal-browser` service runs the Playwright server in Microsoft's
pinned Playwright image; it fetches `playwright-core` of the image's version from npm when it
starts.

| Lane | Tag | Needs | What runs |
| --- | --- | --- | --- |
| core | `lane-core` | step-robot and the native tools listed in `scripts/e2e/robot/battery/common/core-tools.txt` | OVCS crates (`sequent-core`, `velvet`) without services |
| plurality | none (`scripts/e2e/robot/plurality.robot`) | The backend E2E stack | The five-ballot plurality election and the benchmarks: votes per second, and 10,000- and 100,000-ballot tallies |
| stack | `lane-stack` | The backend E2E stack | Import, key ceremony, publication, casts and tally through `step-cli`, Hasura and harvest |
| browser | `lane-browser` | The stack and `.devcontainer/docker-compose-robot-portal.yml` | The OVCS voting and admin portals in headless Chromium |

`scripts/e2e/run-battery.sh` (also `scripts/e2e/run.sh --suite battery`) builds what the selected
lanes need and runs them in order. The core lane needs no services. The other lanes share one stack
that `scripts/e2e/run.sh --keep --bootstrap-only` starts in a Compose project of the run's own, under
its project lock, and that `scripts/e2e/run.sh --down` removes. A run never touches a developer stack
or another run's project. No Python runs on the way: `step-robot project-lock` holds the project
lock (the lock `scripts/e2e/project_lock.py` takes for the Python journeys, so the two exclude each
other), and the driver's `step-robot bootstrap` waits for the super tenant, enrols the
administrator and registers and enrols the trustees.

The runner's own tests are step-robot's Rust tests, with shell fakes for Docker:
`cargo test --locked --manifest-path packages/step-robot/Cargo.toml --target-dir packages/rust-local-target --test run_battery --test project_lock --test sample_memory` from
the checkout root (`STEP_E2E_REQUIRE_TOOLS=1` fails them when a host tool they need is missing instead of
skipping them). The project lock is inherited by every process the run starts, the memory sampler
and the lane watchdog included, so a project stays claimed until the last of them ends.

## First start

1. Build step-robot and the native tools of the core lane once:
   `STEP_E2E_BINARIES=battery scripts/e2e/build.sh`. It builds the runner, the PC-08 importer and the tools in
   `core-tools.txt` into `.cache/backend-e2e/bin`.
2. Check the suites without Docker: `scripts/e2e/run-battery.sh --dry-run-only`. It runs
   step-robot's dry run per lane, `step-robot check-harness` and a coverage report, and fails when
   the selection picks no case. The harness tools are step-robot subcommands: the runner uses
   `STEP_E2E_STEP_ROBOT`, else (with `--skip-build`) the step-robot in `STEP_E2E_BIN_DIR` when it
   runs on the host, else it builds `packages/rust-local-target/debug/step-robot` with cargo.
3. Run the core lane: `scripts/e2e/run-battery.sh --lanes core --skip-build`.
4. Read `coverage/coverage.md` under the output directory the runner prints at the start
   (`.cache/backend-e2e/<project>` by default), and open every lane's stories, steps and failures
   in the [Election Test Explorer](https://github.com/sequentech/step/blob/ovcs/packages/election-test-explorer/README.md):
   `node packages/election-test-explorer/index.mjs serve <output dir>`. Each lane's
   `robot/<lane>/output.xml` is Robot's schema 5 for any other result tool.

### Evidence, downloads and portal views

Every failed case, and the first passing case with an election event in each suite file, keeps
its evidence in `robot/<lane>/evidence/<test id>/`: the election event export (without the
bulletin boards' signing keys), the tally results and reports, the electoral log, the event's task
logs, and the data the Explorer renders as the **event and the tally in the admin portal** and
the **ballot in the voting portal**, with the portals' own code. The Explorer lists the files
under **Downloads** and shows the views as tabs beside the story. Set `STEP_E2E_EVIDENCE=` (empty)
to turn capture off. To see the views live rather than as tables, build the embeds once and hand
them to the Explorer:

```bash
scripts/e2e/build-explorer-embeds.sh .cache/explorer-embeds
node packages/election-test-explorer/index.mjs serve <output dir> --embeds .cache/explorer-embeds
```

The Explorer also lists every tag with its count, suggests tags, suites and files as you search
(`tag:`, `suite:` and `file:` terms combine), and explains a failure: the step that failed, the
error, expected against actual, what such an error usually means, and a link that opens the
download or portal view tab the failed step is about.

### Replaying a test, coverage, families, benchmarks and history

Every test in the Explorer shows the command that runs it again locally, with a copy button:
`scripts/e2e/run-battery.sh --lanes L --paths P --test 'NAME' --seed N`, with the lane, the paths
and the background seed of the run it came from (step-robot records the product, lane, paths,
commit and Actions run id in each lane's Explorer data). The name is a `--test` pattern that matches
only that test (`*`, `?` and `[` written `[*]`, `[?]` and `[[]`). A failed test's command is also in
the failure panel and in the CI job summary.

Served from the whole output directory, the Explorer adds views beside **Tests**:

- **Coverage**: every reviewed configuration row of `coverage/row-states.json` with its state, and
  each level with its credits and the cases that cover it; a case opens its test. In the test list,
  `field:scope.field` and `value:level` find the tests that cover a field or level.
- **Enum variants**: from `coverage/enum-variants.json` when the run has one, which variants of each
  enum, for each row that maps to it, are covered at runtime, only through the admin portal, only in storage, refused,
  unreachable or missing.
- **Families**: each battery family's rows (`scripts/e2e/robot/battery/*/family.json`) as a grid of
  its five factors, with the matched controls and the four corners marked and each row's case and
  status.
- **Benchmarks**: each metric of `benchmarks/run.json` (or an older run's `tally-benchmark/run.json`)
  with its value, allowance, verdict and a sparkline of the recorded runs.
- **Slowest**: per lane, the slowest tests and story steps; the test list can also be ordered by
  duration.
- **History**: with `--history FILE`, each test's pass rate and duration trend over recorded runs,
  and the tests that both passed and failed on one commit (flaky), a re-run's attempt included: each
  attempt of a run is recorded beside the first.

A generated election a test failed on (`random-election/<seed>.json`) is shown on that test with the
command that replays it, rebuilt from its seed, its lane and the run's product. Compare two runs
(results directories or Actions run ids) with
`node packages/election-test-explorer/index.mjs diff A B --out NEW_DIR`: status changes, new and
removed tests, and durations that changed by more than 20% (when either is at least one second; a
test that took 0 ms or was untimed before is slower once it takes a second). A test the other run
did not reach (another lane or shard, other paths, the `pr` browser set) is listed as not run there,
not as new or removed. A lane counts as whole only when the report holds every shard the full run's
plan gave it (each shard records its name and the plan, `Shard` and `Plan`); with a shard's report
missing, the lane is only the paths its other shards list.

A stack run needs free space for Docker's data and the results: below `STEP_E2E_MIN_FREE_GB`
(20 GB by default) the run stops before the stack starts and before each lane.

## Run it

```bash
# Every lane; the browser lane runs only the cases tagged pr
scripts/e2e/run-battery.sh

# All browser cases compatible with a stack without a credential issuer
scripts/e2e/run-battery.sh --lanes browser --nightly

# The signed-ballot and paper-grid stories use a disposable test issuer
STEP_E2E_CREDENTIAL_ISSUER=test scripts/e2e/run-battery.sh --lanes browser --nightly --paths portal/voter-options.robot

# One family of the stack lane
scripts/e2e/run-battery.sh --lanes stack --paths tally

# The plurality election with 1,000 registered voters, as CI runs it; five of them cast
STEP_ROBOT_ELECTORATE=1000 scripts/e2e/run-battery.sh --lanes plurality --test 'Five ballots*'

# The plurality lane as CI runs it: that election and the benchmarks
STEP_ROBOT_ELECTORATE=1000 scripts/e2e/run-battery.sh --lanes plurality
```

`--lanes` takes lane names separated by commas, without spaces (`--lanes core,stack`): a name with a
space, a newline or a capital is refused rather than dropped (only lowercase letters, digits,
dashes and commas pass). `--paths event,tally` limits the core, stack and browser lanes
to those battery directories; an entry may also name one suite file, such as
`portal/ballot-layout.robot`. `--include TAG`,
`--exclude TAG` and `--test NAME` narrow every lane. A selection that picks no case fails, in the
dry run and after the run. `--skip-images` and `--skip-build` reuse what an earlier run built.
`--build-only` builds and stops. `--keep` leaves the stack running and prints the command that
removes it, `STEP_E2E_PROJECT=<name> STEP_E2E_OUTPUT_DIR=<results> STEP_E2E_STEP_ROBOT=<its
step-robot> scripts/e2e/run-battery.sh --down`. `--down` checks the project's name first, then
uses that step-robot, or the one the kept run recorded in its results, or `STEP_E2E_BIN_DIR`'s,
provided it has `project-lock`. It runs the recorded one only when the record and the file it
names are the user's own and the file lies in this checkout's bin or cargo target directory: the
results directory is written by other processes too. With none of them it takes the same project
lock with `flock(1)` (`scripts/e2e/flock-claim.sh`) and removes the stack all the same. It never
builds anything: without `flock(1)` either it prints what is missing and the commands that remove
the stack by hand (`docker compose --project-name <name> down --volumes --remove-orphans`).

`STEP_E2E_LANE_MINUTES` gives each lane a budget: past it the lane's step-robot is interrupted
(it stops after the running case and fails the cases left), and the lane fails even when every case
it ran passed. A lane that ended on its own as the budget ran out (the interrupt found no container)
does not fail for it. A `docker kill` that fails while the container still runs, or while
`docker inspect` cannot say whether it does, is retried: three attempts in all. When every attempt
fails, the container is killed outright and the lane fails; only a container Docker reports gone
ends the watchdog without a mark. The lane's
end waits for an interrupt in flight, so a lane the interrupt ended always fails, and the lane is
killed 15 minutes after an interrupt it ignores. The lane's `explorer.json` then says
`"interrupted": true`, so the Explorer's diff never reads that shard as whole, nor the benchmark
cases a stopped plurality lane never reached as removed.

`STEP_E2E_IMAGE_TAG` tags the two portal images: `local` by default, any name, or `tree` for the
HEAD commit plus a digest of uncommitted changes, so two worktrees never share a portal image.
`STEP_E2E_BATTERY_COVERAGE=strict` makes the coverage gate fail the run.

Hasura reads the signing keys from `certs.json` in MinIO. `AWS_S3_JWKS_CACHE_POLICY` in
`.devcontainer/.env.development` is `max-age=30`. A newly imported event can need
time before voters can authenticate. An exported value wins over the file.

### Seeded backgrounds

Two suites draw a background of settings from a seed: `ballot/ballot-backgrounds.robot` (tag
`family:ballot-background`) and the stack case in `tally/background_stack.robot`. The runner takes
the seed from `--seed N`, else `STEP_ROBOT_BACKGROUND_SEED`, else 1, and writes it with the replay
commands to `background-seed.json` in the output directory.

The default battery needs the pinned runner and Step. Two CI shards (`stack-tally` and `browser-portal-voter`)
enable a test credential issuer using mutual TLS. The stack generates test keys for this run.
An optional, separate Robot case in `scripts/e2e/robot/telephone/` also needs the pinned Beyond
`ivr-cli` and a dedicated Valkey store. Its simulated calls stay outside public CI and the coverage totals.

### Random elections

Two suites draw whole elections from seeds and check them against an independent reference
count, which step-robot computes from the product's rules without velvet's or sequent-core's
counting code. Each seed picks one feasible level per factor of the `system`, `marks`, `ranks`,
`sheets` and `weights` batteries of the planning model, with its exclusions and product tags. It
then draws two to four areas (nested or side by side, sometimes weighted), one to three contests of
three to six candidates by plurality at large or instant runoff, and 20 to 200 ballots spread over
the areas. Ballots can be blank, explicitly or implicitly invalid, over-voted or under-voted.
Plurality contests can also have approved and unapproved paper counts. The same seed always draws
the same election, on any machine.

- `tally/random_elections.robot` (core lane) counts each election as the product does.
  `battery_rules decode` encodes every ballot and gives the voting screen's verdict. Velvet gets
  each accepted ballot's plaintext as windmill writes it after decryption (`ballots.csv`), so its
  own decode stage runs, then counts. Besides the figures, the suite checks the winning positions
  and the percentages velvet publishes. One case runs the 200 fixed seeds with the `pinned` and
  `regression` elections of `tally/random-seeds.json`; another runs the run's seed (`RANDOM_SEED`,
  the same as the background seed: `--seed N`, else `STEP_ROBOT_BACKGROUND_SEED`, else 1). The nightly run adds 100 seeds
  derived from the run id (`STEP_ROBOT_RANDOM_EXTRA_SEEDS`).
  It takes one to two minutes.
- `tally/random_election_stack.robot` (the `stack-tally` shard) runs the seed's election end to end
  on its first 30 ballots: import, one voter per ballot, key ceremony, publication, encrypted votes,
  every paper count of the election entered through harvest (approved, disapproved or left
  pending), and the tally. It compares the stored contest results, every area's results (parent
  areas included) and the instant-runoff rounds with the reference. A manual run uses one election
  and a nightly run uses three (`STEP_ROBOT_RANDOM_STACK_SEEDS`), and a second case runs the
  `stack` elections of `tally/random-seeds.json` on every run. A third case, the tie-break case,
  pauses on a tie, resolves it as an administrator would and checks the rerun (see "Ties and lots"
  below).

An election can have one area, or a parent region with weighted children and sometimes an area
beside it; contests counted by different algorithms; a plurality contest with a write-in line; and
ranked ballots that rank more candidates than the contest allows.

The `pinned`, `regression` and `stack` lists of `tally/random-seeds.json` (version 2) name election
files in `tally/random-elections/`, each with its seed and a note. A file is the election the
generator drew, so a later change to the generator does not change what it checks. Draw one with
`step-robot random-elections draw --seed N [--product P] [--stack]` and add its `.license` file.
`tally/random-fingerprints.json` records, per product, a digest of each fixed seed's election: the
fixed-seed case fails, naming the seeds, when the generator draws another election for one. After a
deliberate change to the generator, rewrite it with `step-robot random-elections fingerprints
--write`.

Velvet's results must match the reference, and they must also hold without it: valid, blank and
invalid votes add up to the votes cast, the areas add up to the contest, no refused ballot is
counted, and as many candidates are elected as there are seats, but for seats a tie leaves to an
external procedure. Ties are checked exactly (see "Ties and lots" below). A failing election is
shrunk:
fewer ballots (halves first, then one at a time), then fewer candidates, contests and areas, then
factor defaults, for as long as it still fails the same way. The result is written to
`random-election/<seed>.json` in the results directory. The record holds the election, both counts,
the problems found, its size before shrinking and the replay command, which the failure message
also prints:

```bash
scripts/e2e/run-battery.sh --lanes core --paths tally/random_elections.robot --seed 33 \
    --test "Velvet counts the random election of RANDOM_SEED as the reference does"
```

When a nightly seed fails, draw its election file
(`step-robot random-elections draw --seed N`) and add it to the `regression` list of
`tally/random-seeds.json` with a note, so that every run checks it from then on. Do not adjust the
reference count to a product result. Each rule in it cites the product code it restates.

**Ties and lots.** Velvet settles every tie by the contest's tie-breaking policy and records how
(see "Ties and lots" in the velvet pipes documentation,
`docs/docusaurus/docs/07-developers/07-velvet/02-pipes.md`). The checks follow it exactly:

- A contest whose last instant-runoff round is a full tie settled by lot must publish the round's
  winner, the candidate the recorded lot drew among the tied ones; one left to an external
  procedure must publish no winner and record the tie as pending.
- When more candidates tie for the last seats of a count (a plurality contest, an area or a
  parent's aggregate) than there are seats left, the reference elects the candidates above the tie.
  By lot, the product must also elect one distinct tied candidate per seat left, the ones its
  recorded draw names; under an external procedure those seats stay empty and the tie is pending.
- The core lane gives velvet a lot seed derived from the election's seed (the seed in 64
  hexadecimal digits, the do-tally pipe's `lot_seed`), so an election draws the same lots on every
  run, and checks that each recorded lot names that seed. In both lanes the harness redoes every
  recorded draw from its seed with its own implementation of velvet's procedure
  (`libraries/random_election/lot.rs`) and checks that each tie settled by lot is one of them.
- Each recorded draw must be a draw of the tie the reference finds, not only name one of its
  candidates: the contest's scope, the round (none for a tie for the last seats), the tied
  candidates' votes, the sorted tied candidates (those the earlier draws of the same tie left), the
  seats and the seat it fills. A tie the contest leaves to an external procedure has no draw. A
  tie of no votes, as in a contest nobody voted in, is a tie like any other.
- The stack lane lets velvet draw its seed, and checks that every lot of a tally run names the one
  seed its results event records (`annotations.lot`). A draw, or a tie the run carried, recorded as
  carried from an earlier run must name a seed and results event the harness saw an earlier run of
  the same tally session draw from: none in the core lane or in a session's first run, so there
  any carried draw fails; the first run's seed and results event in the tie-break case's rerun. The
  record under test names its own origin, so redoing the draw from that seed alone would let any
  draw pass as carried. Windmill pauses a tally whose contest has a
  tie left to an external procedure until an administrator resolves it, so the stack runs a drawn
  election with its ties settled by lot; a tie in an area's breakdown does not pause it and stays
  pending.
- The tie-break case runs `tally/random-elections/stack-external-and-lot-ties.json` as its contests
  leave their ties: Mayor ties Ada and Bo under an external procedure (area City ties them too,
  area Harbour ties all three) and Council ties Di and Ed under a lot. The tally pauses with one
  pending resolution, Mayor's tie. The case resolves it for Bo with
  `step-cli step submit-tally-resolution` (the `submit_tally_resolution` action the admin portal
  calls) and waits for the rerun. The rerun must store new results that elect Bo by the resolution
  in Mayor and in City, whose tie is the same, keep Harbour's other tie pending, keep the candidates
  the first run's lots drew for Council, with each draw carried from the first run's seed and
  results event, and draw from a fresh seed of its own. Every rerun of a tally session keeps the draws of the ties any
  earlier run of the session drew, where it finds them unchanged, even after runs that did not
  meet them (see "Draws carried from an earlier run" in the velvet pipes documentation).
- The two-seat case runs `tally/random-elections/stack-external-tie-two-seats.json`: Board ties
  Ada, Bo and Cy for two seats under an external procedure, one tie-break record per seat. The
  case gives the first seat to Ada and the second to Bo, then revises the first seat for Cy with
  `step-cli step submit-tally-resolution --resolution-id`, naming the first seat's record. The
  changed decision sets the second seat's record aside (`superseded`, never applied) and the
  rerun waits for the seat Ada and Bo now tie for in a new record. While it waits, the case
  revises the first seat back for Ada: that waiting record is set aside too, and the rerun waits
  for the seat Bo and Cy tie for again rather than applying the set-aside decision for Bo; giving
  it to Cy elects Ada and Cy. Every stop checks the session's records and their statuses, and
  compares the stored results with the reference count as the other cases do, with the seats
  decided so far.
- A revision sets aside every later tie-break record of its contest, decided or waiting, even
  one the latest results would not need: the stored results do not say which decisions a count
  applied, so the tie lineage is not known when the revision is submitted. With the same ballots
  every live record is one the latest results apply, so this only matters for records left from
  before records were set aside. The admin portal lists the earlier seats as revisable while a
  later seat waits and warns how many later records a revision sets aside; each set-aside is in
  the electoral log (`TallyTieResolutionsSuperseded`). See `do_tally` in the velvet pipes
  documentation.

The regression elections `seed-527653222699-tie-by-lot.json` and
`seed-161-pending-external-tie.json` hold a full tie by lot and a full tie left to an external
procedure. Before velvet recorded its lots, mark-winners elected the first name among tied counts,
and these elections failed, as did the fixed seeds 30, 102, 161 and 197 on OVCS whenever the lot
drew another candidate.

### Benchmarks

`plurality.robot` holds three benchmark cases (tag `benchmark`), after the five-ballot election.
Each starts with "this case is the ... benchmark", which measures the runner, and ends with "every
benchmark of this case should be within its recorded runs", which measures it again and judges
every value the case measured. Their keywords are in `PluralityElection`; the judging is
`packages/step-robot/src/libraries/benchmark.rs`, whose documentation also describes `run.json`.

| Case | What it does |
| --- | --- |
| "Eight voters at a time cast ballots no slower than the recorded runs" | 6,000 voters in two areas. Eight virtual voters at a time each sign a voter in on the event's realm (authorization code, as the portal) and cast a ballot encrypted beforehand with `step-cli load encrypt` through `InsertCastVote`, one voter after another. Casts completed in the first 15 seconds warm the stack up; those completed in the next 60 count. Any refused cast fails the case |
| "Ten thousand ballots in ten areas are tallied no slower than the recorded runs" | 10,000 voters in ten areas, filled as below and tallied: the reference of the tally's scaling |
| "A hundred thousand ballots in ten areas are tallied no slower than the recorded runs" | 100,000 voters in ten areas of one two-seat contest. In every area four voters cast through the voting portal, and `step-cli step duplicate-votes --ballot-id ID --username-prefix PREFIX --offset N --num-votes M` copies each of their ballots to the next voters of the area, in username order, through the ballot box's own code. The tally must give Alice 70,000, Bob 60,000 and Carol 40,000 |

`step-cli load` was not used for the votes per second: its k6 and Chromium engines need k6 or
Node with Playwright, which the driver image does not have, and it runs a fixed number of
journeys rather than a timed window after a warm-up. The case drives the same cast path the
plurality library uses, from the driver, inside the Compose network.

Every plurality run applies `.devcontainer/docker-compose-robot-benchmark.yml`. It limits Windmill
to two CPUs and 2.5 GiB and each trustee to one CPU and 768 MiB, gives every other service whose
memory is judged a fixed limit (`harvest` 512 MiB, `keycloak` 3 GiB, `postgres` 3 GiB,
`postgres-b4v6` 512 MiB) and Keycloak a fixed heap (`JAVA_OPTS_KC_HEAP=-Xms512m -Xmx1536m`; `kc.sh`
otherwise sizes it at 70% of the container's memory, or of the host's without a limit), sets
Windmill's database pools to eight connections (their default is two per CPU, too few for the
import), gives the driver the database settings `duplicate-votes` needs, and names the stores the
storage benchmarks size. The limits add up to 11 GiB, so they fit GitHub's standard runner for a
public repository (`ubuntu-24.04`: 4 CPUs, 16 GB) with room for the services without one and the
runner itself; `packages/step-robot/tests/harness_tools.rs` keeps the sum at most 12 GiB and checks
that every sampled service has a limit.

#### Metrics

A benchmark is keyed by product, shape and metric, for example
`ovcs/100000x10/tally_seconds`; values of other keys are never compared. The shape is the
electorate and the areas, and for the load its voters at a time and measured seconds
(`6000x2-8voters-60s`).

| Metric | Case | Unit | Better | Kind | Tolerance |
| --- | --- | --- | --- | --- | --- |
| `casts_per_second`: accepted casts completed in the window, per second | load | ballots/s | higher | normalised, all cores | 15%, up to 30% |
| `cast_p50_ms`: `InsertCastVote`'s median latency | load | ms | lower | normalised, all cores | 15%, up to 30% |
| `cast_p99_ms`: its 99th percentile | load | ms | lower | normalised, all cores | report only |
| `login_p50_ms`: the voter's sign-in | load | ms | lower | normalised, all cores | report only |
| `voter_import_seconds`: `import-voters` | 100,000 | s | lower | normalised, all cores | report only |
| `ballot_box_fill_seconds`: the portal casts and the copies | 100,000 | s | lower | normalised, all cores | report only |
| `key_ceremony_seconds`: start to success | 100,000 | s | lower | normalised, one core | 10%, up to 20%, and at least one tick |
| `tally_seconds`: `start-tally` to success | 10,000 and 100,000 | s | lower | normalised, one core | 10%, up to 20%, and at least one tick |
| `tally_ms_per_ballot` | 10,000 and 100,000 | ms | lower | normalised, one core | report only (the tally's time and its marginal cost judge it) |
| `tally_marginal_ms_per_ballot`: (the 100,000 tally's time − the 10,000 tally's) / 90,000 ballots | 100,000 | ms | lower | normalised, one core | 10%, up to 20%, and at least two ticks' share |
| `mixing_ms_per_ballot`, `decryption_ms_per_ballot`, `results_ms_per_ballot` | 100,000 | ms | lower | normalised, one core | 10%, up to 20%, and at least one tick |
| `results_documents_seconds`: from the tally's success to the results PDFs' archive | 100,000 | s | lower | normalised, one core | 10%, up to 20%, and at least one tick |
| `ballot_box_bytes_per_ballot` | load | B | lower | absolute | report only |
| `ballot_box_bytes_per_ballot` | 100,000 | B | lower | absolute | 2%, up to 5% |
| `electoral_log_bytes_per_ballot` | load | B | lower | absolute | report only |
| `bulletin_board_bytes_per_ballot`: the tally's growth | 100,000 | B | lower | absolute | 2%, up to 5% |
| `peak_memory_<service>` | 100,000 | MiB | lower | absolute | the memory rule below |

A value fails when it is worse than the median of its key's recorded values by more than the
tolerance. The recorded values' own spread widens the tolerance, up to the second figure, so a
noisy history cannot fail a run as good as the runs it holds and one bad recorded run cannot hide a
large change. Each key keeps its last five values. A key with fewer than three recorded values has
no baseline yet: its value is shown as `no-baseline`, recorded, and fails nothing, so one early run
cannot set the bar. The key ceremony, the tally, its phases and the results documents advance when
Windmill's beat reviews the boards, every 15 seconds by default on both lines
(`review_boards_interval`), and the driver sees their end at its next poll of the work's status
(every second for the ceremony and the tally, every half second for the documents; the phases come
from the tally's execution timestamps, without a poll). So their time moves by up to one tick and
one poll with no change in the work: they may exceed their recorded runs by that quantum (16
seconds for the tally, or its share per ballot) even when that is more than the tolerance. The
quantum is wall time, which a faster runner does not shorten, so it is added after the recorded
values are scaled to this runner. The ticks a run waits do not get shorter on a faster runner
either, so a time of its own (not the marginal cost) is also credited towards its median as
recorded, by at most one quantum: the allowance is the larger of the scaled median plus the
tolerance and the scaled median plus `min(max(recorded median − scaled median, 0), quantum)` plus
the quantum, never above the larger of the scaled median plus the tolerance and the scaled median
plus two quanta, nor above the median as recorded plus one quantum: a time later than that passes
only within the tolerance of the scaled median, as it would without the credit (so granting the
credit only to a time within one quantum of its median as recorded, as a review proposed, would
change no verdict). Round 10 also capped the credit at the tolerance's share of the scaled median,
which bound only times under quantum / tolerance (about 160 s), the tick-bound ones, and failed
them one tick late on a runner about 18% faster: 30 s recorded on a runner 20% slower is 25 s
scaled, was allowed 25 + 2.5 + 16 = 43.5 s and failed a run of 45 s; it is allowed 25 + 5 + 16 =
46 s. The 100,000-ballot tally and the marginal cost were not changed by that cap. In a release 10.1 lane a 10,000-ballot tally of 106.5 s, one tick
after its recorded runs' 91.5 s, failed against 104.2 s allowed: the tick was added to the
recorded runs scaled down to 87.3 s for a runner 4% faster; it is now allowed 87.3 + 4.2 + 16 =
107.5 s. A 45 s tally against 30 s recorded at 9,000 signatures per second, judged at 9,500
(28.4 s scaled), is allowed 28.4 + 1.6 + 16 = 46 s. On a much faster runner a run one tick later
than its recorded runs as recorded can fail; one tick after them scaled to this runner always
passes. The credit is capped because CI's runners differ far more than a tick's worth: four
plurality lanes measured one-core rates of 7,964 to 12,800 signatures per second (an AMD EPYC
9V74 against Xeon 6975P-C and 6973P-C runners, 61% apart; within one runner model the rates
varied by up to 7%), and crediting the whole difference let a slower work through. With a steady
history (10%) the largest slowdown over the recorded runs scaled to this runner that passes is
(in brackets, with the whole difference credited, as before; OVCS sizes: 46.4 s, 230.4 s, 2.03 ms):

| Value | Same runner | Runner 10% faster | Runner 15% faster | Runner 20% faster |
| --- | --- | --- | --- | --- |
| `tally_seconds`, 100,000 ballots (230 s) | 10% | 15.3% (17.6%) | 16.0% (23.0%) | 16.7% (28.3%) |
| `tally_marginal_ms_per_ballot` (2.03 ms) | 17.5% | 19.3% (29.3%) | 20.1% (35.1%) | 21.0% (41.0%) |
| `tally_seconds`, 10,000 ballots (46 s) | 34.5% | 47.9% | 54.7% | 61.4% |
| A fixed overhead on each tally, in seconds (10,000 / 100,000 ballots) | 16.0 / 23.0 | 20.2 / 32.0 | 22.1 / 32.0 | 23.7 / 32.0 |

The last row is the largest fixed overhead (the same seconds added to every tally, whatever its
size) each tally lets through over its recorded runs scaled to this runner; the marginal cost, a
difference of the two, cancels it, so the smaller of the two is what passes every guard: 16 s on
the same runner and 23.7 s on one 20% faster. A fixed 30 s fails the 10,000-ballot tally on
each of these runners (the shared rule's tests hold it on a runner 15% faster at both lines'
sizes).

A recorded history's spread widens each by up to 10 points. The 10,000-ballot tally is mostly
ticks, so a tick is a large share of it on any runner: it is no guard of the work's speed, which
the 100,000-ballot tally and the marginal cost judge. The marginal cost is the difference of two
such times: their ticks cancel, so it earns no credit and scales with the work, and its slack is
two ticks and two polls. A time 30% slower than its recorded runs fails (the shared rule's tests hold
one quantum late passing and 30% slower failing for the seconds, the times per ballot, the phases
and the marginal cost, recorded on a runner 15% faster and on one 15% slower, and a 100,000-ballot
tally and a marginal cost 22% slower fail on runners 15% and 20% faster). `step-cli`'s import polls its task every 3 seconds, so the import's time has that
quantum too (it is report-only); the fill inserts its copies in one command per area, without a
poll.

Report-only values are measured, shown and recorded (unless their calibration drifted past the
bound, below), and never fail: the 99th percentile of a
minute's casts, the sign-in, the import and the fill (on the uncapped services, which other work on
a shared runner slows), the load case's storage (a few thousand ballots, whose per-ballot size the
tables' fixed overhead moves) and the tally's time per ballot (which includes the tally's fixed
cost; `tally_seconds` and the marginal cost judge the tally instead). The marginal cost removes that
fixed cost, so a tally whose time grows faster than its ballots shows there: with the measured runs
below, 56.4 s for 10,000 ballots and 245 s for 100,000 give 2.10 ms per ballot.

Every case requires its values: the load its casts per second, latencies, sign-in and storage, the
10,000 tally its time and time per ballot, the 100,000 tally its import, fill, key ceremony, tally
time, time per ballot, marginal cost, ballot box, bulletin board, results documents and one peak per
limited service sampled. A required value the case did not measure is `missing` and fails the case,
with the reason when the case knows it. The marginal cost needs the 10,000-ballot tally of the same run: when no 10,000-ballot case ran (a narrowed selection) it is not measured and the case says so in a warning; when that case ran and did not finish, failed, or had its tally unjudged, the marginal cost is `missing` and fails the 100,000-ballot case. The absences by design are declared, not missing: the
tally's phases (which fall between two executions when they are short), the results documents when
the archive was already there at the first look, and on release 10.1 the results documents (its
tally stores them before it reports success) and the electoral log (in immudb, which has no tables
to size). A case whose cast window completed no cast fails,
with no latency (none is measured, so none is recorded as 0).

The tally's phases come from the executions the tally session appends
(`sequent_backend.tally_session_execution`, each with its `created_at`). OVCS's executions carry each tally board's phase (`status.boards[].phase`: `BALLOTS_POSTED`,
`MIXING`, `DECRYPTING`, `DECRYPTED`). Mixing runs from the first execution in which a board mixes to
the first in which every board decrypts or has decrypted; decryption from there to the first in
which every board has decrypted; results from there to the execution that names the results event. The precision is
the interval between executions, a few seconds. A phase that begins and ends in the same execution
fell between two executions: it is not seen, and nothing is recorded for it. The results documents are the PDFs' archive
(`results_event.documents.tar_gz_pdfs`), which the post-tally task stores after the tally's success.
The time runs from the driver seeing the tally succeed to it first seeing the archive, checked every
half second right after the tally; the archive's `created_at` is not used, since the task stores it
in a transaction opened before it renders the PDFs. When the archive is already there at the first
check, the time is reported and not recorded. The 10,000-ballot case waits for its documents too,
so their generation does not overlap the next case.

The stores are sized with `pg_total_relation_size` (indexes and TOAST included) before and after the
ballots arrive, divided by the ballots: the fill for the ballot box, the tally for the bulletin
board, the load's casts for the ballot box and the electoral log.

| Store | What counts |
| --- | --- |
| Ballot box | `ballot_box_%` tables of the event's electoral-log database (partitions included), which the base database's `electoral_log_events` names |
| Electoral log | `electoral_log_%` and `trellis_%` tables of the event's electoral-log database |
| Bulletin board | Every table of `postgres-b4v6`'s `b4` database plus the objects of the `wbraid-messages` bucket, which holds every message body |

#### Calibration

Runners differ in speed, so a time is scaled by the runner's rate of Ed25519 signatures per second
before it is compared: a time scales inversely with it, a rate proportionally. Work inside the
CPU-capped services (the key ceremony, the tally and its phases, the results documents) is scaled by
the rate on one core; work spread over uncapped services (Keycloak, Hasura, harvest, PostgreSQL:
the import, the fill, casting under load) by the rate on every core the driver sees. Sizes and
memory are absolute and never scaled.

The one-core rate is the fastest of five one-second rounds, since other work on the runner only
slows a round; the all-core rate is the best of three five-second rounds, each corrected for the
stack's level during it (below). Each case measures both rates before its work and after it, each time once the whole stack
has gone idle, and a case whose stack does not go idle fails. The run script's sampler writes the
CPU time (`cpu.stat`'s `usage_usec`) of every running container of the Compose project: the limited
services beside their memory, and every other one (Hasura, the queues, the object store, the
portals' backends...) on a CPU-only line. A calibration waits until those containers together have
used less than the idle bound over the last few sampler rounds: four of the sampler's intervals,
read from the spacing of its samples, and at least 5 seconds, so a sampler slowed down by a busy
host still says whether the stack is idle. The bound is 30% of the runner's cores (1.2 cores on
CI's four-core runners). It was set from CI's real runners: in the 25 calibrations of four
plurality lanes on four-core runners (OVCS runs 50506344732 and 50520899163, release 10.1 runs
50506348854 and 50515902206, Intel Xeon 6975P-C and 6973P-C and AMD EPYC 9V74) the idle stack
used 0.04 to 0.97 of a core, Windmill's post-tally work most of the top of it. On release 10.1 the
benchmark overlay checks RabbitMQ's health by connecting to its AMQP port: the base file's
`rabbitmq-diagnostics` healthcheck took 0.55 of a core, every 5 seconds, which would have left the
bound no room. The calibration before a case's work also waits for the level to settle: the CPU of
the last window may be at most 7.5% of the cores (0.3 of a core on CI's runners) under the CPU of
the window before it, so the previous case's work has finished winding down. A calibration waits at
most 180 seconds; once a wait of the run has timed out, the next ones wait at most 20 seconds, so a
stack that never goes idle fails its cases without adding minutes per calibration, and a wait that
finds the stack idle gives the later ones their full 180 seconds again (a level that is idle but
still falling when the wait ends is idle). The sampler also measures the stack while the rates are
measured (the driver, which signs, is not one of the containers it watches): a stack that used more
than the idle bound then made a busy calibration too. A busy calibration (not idle, or busy while
it measured) does not measure the runner, and a stack that stays busy (a change that leaves
a task spinning) is a regression of its own. A calibration without any CPU samples when
`STEP_E2E_REQUIRE_TOOLS=1`, which CI sets, or one where any listed container had no CPU sample over
the window (its cgroup was not resolved, it was recreated, or it was not running when the sampler
started), whether the wait ended idle or busy, or one without samples of the time its rates were
measured or of each all-core round, cannot say whether the stack was idle: under `STEP_E2E_REQUIRE_TOOLS=1` it fails its
case. Locally it calibrates and says so. Each wait (how long, whether the
stack went idle, its cores, the bound, the busiest containers of a busy stack and the containers
without a sample) is recorded in `run.json`'s `cases`, in the summary and in the Explorer, beside
each calibration's rates and the stack's cores.

The stack may not be busier after a case's work than before it by more than 15% of the runner's
cores (0.6 of a core on CI's runners): the calibration after the work would measure the runner
beside the work the case left running. In the lanes above the level after a case was up to 0.75 of
a core above the level before it when the calibration after the work did not wait for it, and fell
back to 0.1 to 0.2 of a core within seconds of the work's end. So the calibration after the work
waits for the stack to be under the level before it plus that share (and under the idle bound), and
a level that does not come back within the wait makes it a busy calibration. A level that fell is
no reason: the calibration after the work saw more of the runner, not less, and the all-core rate
is corrected for the stack's level in both calibrations (below).

`STEP_ROBOT_BENCHMARK_BUSY` controls how CI handles a busy calibration. It defaults to
`fail` for runs that record benchmark history. Other runs use `warn` because shared CPU
load on a hosted runner can make an idle stack look busy.

- Every run fails on a value judged slower or worse than its recorded runs, a missing value,
  a runner too noisy to judge, an OOM kill, a stopped sampler, a refused cast, and a calibration
  without the CPU samples to say whether the stack was idle.
- In `warn` mode, a busy calibration produces a warning. The case uses its measured values
  without updating the history. The warning appears in the step's log, the job summary, a `::warning`
  annotation on the shard's check, `run.json`'s case `warnings` and the Explorer. A 10,000-ballot
  case that only warned is still the reference of the 100,000-ballot case's marginal cost, which is
  judged, and that case records nothing either. A drift past 10% (of either rate) when only the
  calibration before the work was busy only warns too: that calibration is the one the stack
  disturbed, and the work then ended its level. The normalised values on the rate that moved are
  `unjudged`, and the warning names them. A case so left with no normalised value judged fails, in
  warn mode too, with an error in `run.json`'s case `errors`, the summary ("Nothing judged") and an
  `::error` annotation: no case of the suite has judged values on both rates (its all-core times
  are report-only), so in practice every such drift fails its case, and the excuse only spares the
  next case: a 10,000-ballot case whose tally was left unjudged excuses the 100,000-ballot case's
  marginal cost, with a warning, instead of failing it as missing. Round 11 let the case pass
  judged on nothing. Any drift when the stack was still busy after the
  work (or its idle level rose to it), alone or on both sides of the work, fails as too noisy. Only the
  calibrations a case is judged with give busy reasons or must have CPU samples: a first
  calibration after the work that was taken again for its drift is neither.
- Runs that record benchmark history fail on busy calibrations. Failed values never enter
  the history.

A normalised value is scaled once, by the mean of its own calibration's two rates (one core for a
one-core metric, all cores for an all-core one), and its drift is how far that rate moved between
them. The mean is within half the drift of either rate, so the value's tolerance is widened by half
its drift, never past the metric's largest tolerance (20% for a time, 30% for the load), shown as
"tolerance widened by ... points for the runner's drift" in the table. The mean can itself be off
by up to half the drift from the speed the runner had during the work, so at the 10% bound the
worst case lets through more than the tolerance says: a time may be 20% over its recorded runs
scaled by a mean up to 5% too slow, about 26% slower than the runner's speed during the work
(1.20 / 0.95), and casts per second may be 30% under a baseline scaled by a mean up to 5% too
fast, about 33.5% lower (0.70 × 0.95). Without drift and with a steady history, a time more than
10% slower (and more than one tick, for work Windmill's beat advances) or a load more than 15% lower
than its recorded runs fails.

The all-core rate is taken on the cores the stack left free: each all-core round's rate is
multiplied by `cores / (cores − stack)`, the stack's cores being its level during that round, never
more than the idle bound, and the best corrected round counts. A round lasts five seconds: every
core signing stretches the sampler's one-second rounds to 1.1 to 1.4 seconds (a release 10.1 lane),
and the stack's CPU time is interpolated at the round's start and at its end between the samples on
either side of each, so its level is what the stack used over the round itself. The CPU time is
cumulative, so across a gap in the sampler's rounds (samples more than 3 seconds apart, up to 10)
the interpolation spreads the gap's CPU over it, each round on either side of an edge getting its
share of the gap's time: the rounds keep a level, and a warning names the round and the gap
(`sample_gap_ms` in `run.json`'s calibration rounds). A level spread over a gap can carry part of
a burst that fell outside its round and overstate the cores free (by up to about 14% for a
short burst in a gap of 7 to 10 seconds), so a case whose calibration spread a gap is judged and
nothing of it is recorded. Round 11 dropped a round with a gap at its
edge, and the rounds run back to back, so one gap at an inner edge dropped both rounds beside it
and the case failed with one left (about one case in 16 with half a percent of the sampler's
rounds slow). A service sampled near the round but not on both sides of one of its ends (a
sampler that started late or stopped) leaves the round without a level, rather than a level that
leaves it out; such a round is dropped, with a warning, while two others have one, and only with
fewer left is the calibration without a correction round by round, which
`STEP_E2E_REQUIRE_TOOLS=1` fails. The samples of a calibration are read once the sampler's round after the
first one past its end has begun: the sampler appends a round's services one by one, and a read
while it was half written left the services not yet written without a sample past the end, which
dropped the last round of both tallies' calibrations after the work in a release 10.1 lane. Round 9 divided the CPU time between the first and last
samples within the round by the time between them, which read a one-second burst between samples
2.2 seconds apart at twice its share of the round, and the best of the three rounds then took the
inflated round: a stack bursting two cores for one second in every five failed about one case in
ten as too noisy. Interpolated, such a stack reads within 0.11 of a core of its 0.4, wherever the
round and the sampler's rounds fall (the error is at most a share of a sampler's round of work at
each end). Three-second rounds held two samples
1.3 seconds apart, too few: most rounds of that lane had no level. Round 8 corrected the fastest round by the stack's level
over the whole calibration, which over-corrected: a bursty idle stack's fastest round is the one it
paused in. Levels of 0.97, 0.04 and 0.5 of a core over three rounds over-corrected by 13%, and a
review's simulation of 0.1 of a core with bursts of 1.5 cores for 3 seconds every 15 gave 23% of
false drift on the load cases, after which inflated calibrations in the history let a 25% drop pass
a third of the time. Without samples of each round the fastest round is corrected by the stack's
level while the rates were measured, or when the wait ended; under `STEP_E2E_REQUIRE_TOOLS=1` that
fails the case (above). The values recorded with the round-by-round correction say so
(`"stack_corrected": "per_round"` in `history.json`) and are compared only with values that do, and
values without it only with values without it: values recorded before it (round 8's `true`) have no
baseline until three pushes recorded corrected ones. Without the correction a load the stack keeps up at both
calibrations (under the bound, so idle) lowers the all-core rate the history's values are scaled
to: at 1.2 of four cores the rate falls to 70%, so casts per second could fall to 0.70 × 0.85 =
0.595 of their recorded runs at the 15% tolerance (40.5% lower) or 0.70 × 0.70 = 0.49 at the 30%
largest (51% lower) and pass; at the measured top of the idle level, 0.97 of a core, 1 − 0.7575 ×
0.85 = 36% lower passed. With it the history is scaled to the rate on the free cores, so a load
the calibrations see costs the judged all-core values nothing, and the worst case left is the
rule's own: 15% lower, 30% with a spread history, and 33.5% at the 10% drift bound (above). Two
things the correction cannot see: a stack that takes less of a core from the signing threads than
it uses (the scheduler shares the cores between them and the stack), which makes the corrected rate
too high and the judgement stricter, by at most 4 / (4 − 1.2) × 4 / (4 + 1.2) = 1.10 at the bound,
never more lenient; and a core's second hardware thread, which a load on its sibling slows more
than its share. The idle skew between runs (0.04 of a core in one run, 0.97 in another) is the same
correction: each run's rate is the one on its own free cores.

Only the load's values use the all-core rate: `casts_per_second` and `cast_p50_ms` (judged),
`cast_p99_ms` and `login_p50_ms` (report only), and the 100,000-ballot case's
`voter_import_seconds` and `ballot_box_fill_seconds` (report only). The key ceremony, the tally,
its phases, its marginal cost and the results documents use the one-core rate, which the stack
within the bound does not lower: it leaves the one signing thread a core of its own, so the
one-core rate is not corrected.

Beyond 10% the runner itself changed speed (both calibrations were taken with the stack idle): the
case waits for the idle stack and calibrates once more, and when the drift is still beyond 10% it
fails on every run, subject to the busy calibration rules above, with "the
runner is too noisy to judge this case", which gives the all-core rates as corrected for the stack,
with the rates measured and the stack's cores beside each: its
judged normalised values are `unjudged`, and nothing of the case is recorded. Only the rates the
case's judged values use count: a report-only value is never judged, so its calibration's drift
fails nothing (the 100,000-ballot case's all-core values, the import and the fill, are all
report-only) and the value is shown but not recorded. A drift of the all-core rate therefore never
fails the 100,000-ballot case nor takes its marginal cost away. The absolute values are judged
whatever the drift.

#### Memory

While the plurality lane runs, the run script samples every second the working set of
`windmill`, `trustee1`, `trustee2`, `harvest`, `postgres` (Hasura, the electoral log and the ballot box), `postgres-b4v6` (the bulletin board) and `keycloak`: the cgroup's `memory.current` less its inactive file cache, as `docker stats` shows it
(`scripts/e2e/sample-memory.sh`, into `benchmarks/memory.tsv` in the results directory,
which starts with one `# service` line per service and its memory limit). The driver has no Docker access; each benchmark case reads the samples of its own window when it
ends: every case fails on an OOM kill in its window, and the 100,000-ballot case also judges each
service's peak. A kill outside every case's window is not lost: each case also fails on the kills
since the previous case's last calibration (or the lane's start) up to its own work, and on those
while its stack went idle and it calibrated after its work; and the run script fails the run
(`plurality-oom`) on any kill the samples show during the lane, the time after the last case
included. A required service with no running container when the sampler starts is written as a
`# unsampled` line and fails every benchmark case. A limited service with no sample in the
100,000-ballot case's window fails it, a file that names no service fails every case, and so does a
sampler that stopped: a last sample older than three of its rounds before the case's end fails the
case rather than judge a partial window. A round's spacing is the file's `# interval` line, or the
median time between the rounds the file holds when that is longer (under the `docker stats`
fallback a round takes a second or more per container), so a slow sampler is not read as stopped. The
sampler inherits the run script's project lock; it exits as soon as the run script that started it
is gone (killed with SIGKILL, say), so an orphaned sampler never holds the lock. Each case reads
the OOM kills from the moment the case before it judged them, so a kill between two cases is
counted once.
`memory.peak` is not used: it counts the file cache the kernel reclaims before any OOM kill, and
before Linux 6.12 it cannot be reset, so it cannot cover one case. A sample's interval can miss a
peak shorter than a second.

A service's peak fails when it exceeds 80% of the container's memory limit, with or without a
history, or, once its key has three recorded values, when it exceeds their median by more than 10%
or 64 MiB, whichever is more, the tolerance widened by the recorded peaks' spread up to 25%.
Only a service with a memory limit is judged: without one its peak depends on the host's memory (a
release 10.1 run on a 58 GB host saw Keycloak's JVM reach 10.5 GB), so it is reported, recorded and
marked `report-only` in the table, whose note says why. The databases (`postgres`, `postgres-b4v6`,
`postgres-b3`, `immudb`), Keycloak, whose JVM heap grows to its maximum, and Windmill, whose peak
moved from 807 to 998 MiB over three OVCS runs of the same work, and harvest, whose peak moved
from 115 to 201 MiB over runs of the same work, are judged against their limit only, their median shown but never failing:
with the default 128 MB of shared buffers PostgreSQL's working set is mostly the page cache it keeps
active, which moved by 700 MiB between two OVCS runs of the same work, and immudb's is mostly its
in-memory index and page cache (929 to 1,050 MiB in three release 10.1 runs). Each limit leaves the
peaks measured on both lines well under 80% of it. Any OOM kill during a benchmark case fails it: `memory.events`' `oom_kill`, counted across a restart (a container
that restarts gets a new cgroup whose counter starts again at 0, so the sampler adds the kills seen
before), or Docker's `oom` event for the container, which a kill and restart between two samples
leaves even when no sample saw the cgroup's counter. Where the cgroup cannot be read, the sampler
falls back to `docker stats`, and takes the limit from `docker inspect` (`HostConfig.Memory`, 0 for
none), never the host's memory that `docker stats` shows for a container without a limit.

#### Results

Each case rewrites `benchmarks/run.json` (the run's metrics, verdicts, allowances and the values
they were judged against, scaled to this runner), `benchmarks/history.json` (the history read plus
this run's values) and `benchmarks/summary.md` (a table of metric, value, allowance and verdict) in
the results directory. `STEP_ROBOT_BENCHMARK_HISTORY` names the history a run is judged against, a
path in the checkout.

A case records its values in the history only when nothing failed it (a refused cast, a missing
value, an OOM kill, a stopped sampler, a busy calibration, warned or failed, a runner too noisy to
judge), and of those only the ones that passed: a value judged slower or worse is never recorded,
so the baseline never moves towards a regression. A case with a missing value records none of its
values. A value of a commit the history already holds a value of the same key
from is not recorded again, so a re-run of a push counts its commit once. A history that is not one
(not JSON, another `version`, an entry without a key, a value or a calibration), or a
`STEP_ROBOT_BENCHMARK_HISTORY` that names no file, fails every case of the run, and is never judged
against nor overwritten; replace it deliberately, as below. A run without a history leaves the
variable unset: nothing can then fail against a baseline, so the summary and the Explorer say **No
history: nothing judged** in bold, `run.json` has `"history": false`, and in CI the shard's run step
emits a warning and adds a line to the job summary. A dispatch that explicitly resets
the history emits a notice.

In CI, a push to the base branch runs only the plurality shard, without the coverage and Explorer
jobs. When it reached a benchmark, it saves its history as the Actions cache `benchmarks-v1-<product>-g<generation>-<run-id>-<attempt>` (`v1` is the history's format, step-robot's `benchmark::VERSION`, so a history of
another format is never restored; one key per attempt, so a re-run saves too), and later runs
restore the newest one. A push that was slower is not recorded, so a merged slowdown fails every
later run until someone accepts it. To accept an intended change or replace a corrupt history,
reset the history. Raise the repository variable `BENCHMARK_HISTORY_GENERATION`
(unset is 0); the cache keys and the reports carry the generation, so the caches and reports of an
older generation are never restored, and the next push records a first run, whose values have no
baseline until three pushes recorded theirs:

```bash
gh variable set BENCHMARK_HISTORY_GENERATION --body 1   # one more than the current value
```

A manual run on the base branch with the workflow's `reset_benchmark_history` input resets it too,
and records at once, but GitHub offers a manual run only for a workflow the default branch has.

To accept a deliberate change of a few values' level (a new runner image, an accepted trade-off)
without leaving every other value unjudged for three pushes, a manual run on the base branch with
the workflow's `accept_benchmark_keys` input (keys as `product/shape/metric`, comma-separated, as
`run.json` and the summary name them) drops those keys' recorded runs alone
(`STEP_ROBOT_BENCHMARK_ACCEPT`): they are `no-baseline` and record a first value, and every other key
is judged as usual. The run records like a push, in the current generation, and its
`benchmarks/recorded.json` names the keys it accepted, so neither the cache (it saves the newest)
nor the restore from a report (the newest recording run's) brings the dropped runs back. Only a
manual run on the base branch accepts this input. Before any shard runs, the plan job checks the keys against those the plurality lane can
record (`step-robot benchmark-keys`, from the benchmark cases of `plurality.robot` and the services
the benchmark overlay limits): a mistyped key fails the dispatch there, and a key whose case never
recorded a run is still accepted. A list naming no key (blank, or commas alone) fails the check too. A
dispatch that also resets the history ignores the keys (the reset drops every key), and a dispatch
off the base branch ignores both inputs with a `::notice`. Only the keys' values recorded before
the accepting run was created are dropped (`STEP_ROBOT_BENCHMARK_ACCEPT_BEFORE`, which the shard
reads from GitHub and which every attempt of the run shares, failing if it cannot): a re-run of the
dispatch, days later, keeps the values pushes recorded at the new level since, rather than drop
them again (skipping the drop on a second attempt would lose the accept of a first attempt that
failed before it recorded). An accepted key is `no-baseline` until three recording runs hold its new
level: until then any value of it passes, a regression included, so accept only the keys the
change moved and read their next values. A dispatch runs the shards its inputs select: without
`lanes` that is the whole battery, so give `-f lanes=plurality` (as below) to run the benchmarks
alone. The recording runs of the base branch (its pushes and the
dispatches that reset the history or accept keys) share one concurrency group and run one at a time,
so a push in flight never saves its history over the dispatch's record, nor the dispatch over the
push's; GitHub keeps one run of the group pending, and a newer one cancels the pending one, so of
several queued pushes only the last records, and a dispatch cancelled while it waited must be
dispatched again.

```bash
gh workflow run robot-election.yml --ref ovcs -f lanes=plurality \
  -f accept_benchmark_keys=ovcs/10000x10/tally_seconds,ovcs/100000x10/tally_seconds
```

Deleting the caches alone no longer resets the history: the shards would restore it from the
newest recording run's report (below).

A newer recording run never cancels the running one, which finishes and records its benchmarks;
GitHub keeps at most one more run of the group pending, so of several quick pushes the running one
and the last record. The job summary shows each shard's benchmark table, from the copy the secret scan passed,
and the shard's report carries `benchmarks/`. A cache nobody reads for seven days expires, and GitHub evicts the oldest caches past the
repository's limit. A shard that finds no cache takes the history from the newest report of a run on the base branch
that recorded one, within the 30 days reports are kept (`robot-election-shard-plurality`, whose
`benchmarks/history.json` and `benchmarks/recorded.json` say what it recorded and in which
generation; the job needs `actions: read`): a push, or a manual run that reset the history, of the
current generation. It says so in a `::notice`, so an evicted cache does not leave later runs
unjudged until three pushes record again, and a reset is never undone. Each `gh` call is tried
three times; one that keeps failing is a `::warning`, and the shard runs without a history. To
restore the cache itself, re-run the plurality shard of that run: it restores the history from the
report and saves it as the cache again. Only when no recording run of the last 30 days left a
report is there no history; the next push then records a first run.

The census arrives with each voter's password already hashed, with one PBKDF2 round
(`fixtures::write_prehashed_rows`): the import's own 27,500 rounds per voter take hours in a debug
build. Only the voters who cast through the portal ever sign in.

```bash
# One benchmark case
scripts/e2e/run-battery.sh --lanes plurality --test 'A hundred thousand*'
# Judged against a recorded history, e.g. an earlier run's
STEP_ROBOT_BENCHMARK_HISTORY=.cache/benchmarks/history.json scripts/e2e/run-battery.sh --lanes plurality --test '*recorded runs'
```

#### Measured

The latest run, with the rules and limits above, judged against the recorded runs of the run below
and the ones before it, on the same 16-CPU development host while other agents' work shared it
(debug binaries). Each wait is the whole stack's cores against the bound of one core:

| Case | Wait for the idle stack, before / after | Drift, one core / all cores | Result |
| --- | ---: | ---: | --- |
| Load | 0 s (0.55 cores) / 3 s (0.77) | – / 2.6% | passed |
| 10,000 ballots | 0 s (0.22) / 0 s (0.54) | 1.8% / – | passed |
| 100,000 ballots | 0 s (0.52) / 0 s (0.91, Windmill 0.62) | 3.0% / – | passed |

Every judged value was within, among them the 10,000-ballot tally, the 100,000-ballot tally, its
mixing and results per ballot, the key ceremony, the stores' bytes per ballot and every service's
peak (harvest 410 MiB allowed, against its limit only). An earlier run of the same rules with an
idle bound of 0.75 passed too, but its stack measured 0.74 before the load: the whole stack's
background leaves 0.75 no room. No OOM kill, and no service went unsampled.

A run with the limits above and the rules before the idle check counted the whole stack, failed a
case that did not go idle or let only judged values fail on drift (calibrations on the idle stack, half the drift,
the 10% bound, Windmill judged against its limit, `postgres` and `keycloak` at 3 GiB with a
1,536 MiB heap), judged against the three runs further below, on the same 16-CPU development
host while other agents' builds and stacks shared it (debug binaries):

| Case | Wait for the idle stack, before / after | Drift, one core / all cores | Result |
| --- | ---: | ---: | --- |
| Load | 0 s (0.56 cores) / 3 s (0.27) | – / 5.3% | passed |
| 10,000 ballots | 0 s (0.14) / 0 s (0.55) | 7.8% / – | passed |
| 100,000 ballots | 0 s (0.44) / 2 s (0.69), again 9 s (0.69) | 6.7% / 24.8%, again 60.7% | failed: too noisy to judge, and three values (two now) |

| Metric | Value | Allowed | Verdict |
| --- | ---: | ---: | --- |
| `6000x2-8voters-60s/casts_per_second` | 44.3 | – | no-baseline (one recorded value) |
| `6000x2-8voters-60s/cast_p50_ms`, `cast_p99_ms` | 78, 128 | – | no-baseline, report-only |
| `6000x2-8voters-60s/login_p50_ms` | 100 | – | report-only |
| `6000x2-8voters-60s/ballot_box_bytes_per_ballot`, `electoral_log_bytes_per_ballot` | 2,499, 6,150 | – | report-only |
| `10000x10/tally_seconds` | 59.4 | – | no-baseline (two recorded values) |
| `100000x10/voter_import_seconds`, `ballot_box_fill_seconds` | 22.4, 144 | – | unjudged (all cores; report-only now, and not recorded) |
| `100000x10/key_ceremony_seconds` | 16.3 | 40.1 | within |
| `100000x10/tally_seconds` | 284 | 274 | slower (widened by 3.3 points) |
| `100000x10/tally_marginal_ms_per_ballot` | 2.50 | – | no-baseline |
| `100000x10/mixing_ms_per_ballot` | 1.59 | 1.56 | slower |
| `100000x10/results_ms_per_ballot` | 0.264 | 0.389 | within |
| `100000x10/results_documents_seconds` | 26.8 | – | no-baseline |
| `100000x10/ballot_box_bytes_per_ballot`, `bulletin_board_bytes_per_ballot` | 2,145, 769 | 2,198, 784 | within |
| `100000x10/peak_memory_windmill` | 1,054 MiB | 2,048 (80% of 2.5 GiB) | within |
| `100000x10/peak_memory_trustee1`, `trustee2` | 214, 203 MiB | 297, 280 | within |
| `100000x10/peak_memory_harvest` | 201 MiB | 197 | slower (within now: judged against its limit only, 410, 80% of 512 MiB) |
| `100000x10/peak_memory_postgres` | 932 MiB | 2,458 (80% of 3 GiB) | within |
| `100000x10/peak_memory_postgres_b4v6` | 49 MiB | 410 | within |
| `100000x10/peak_memory_keycloak` | 1,416 MiB | 2,458 (80% of 3 GiB) | within |

The stack went idle within seconds of every case (the seven limited services' background work
took 0.14 to 0.69 of a core; the idle check now counts every container of the stack). Other work held the host's cores when the 100,000-ballot case calibrated before its work
(54,773 signatures per second on all cores against 85,000 to 88,000 otherwise): the all-core rate
was 24.8% faster after the work and 60.7% faster when calibrated again, so the case failed as too
noisy to judge, its import and fill unjudged and none of its values recorded. Under the rules above
that drift fails nothing: the import and the fill, the only values the all-core rate scales in this
case, are report-only, shown but not recorded, and the marginal cost is judged. Its one-core rate
held (6.7%), so its one-core times were judged: the tally 284 s against 274 allowed and the mixing
slower by 2%, which the same host contention explains (the capped services wait for cores the
one-core rate does not miss). Harvest's peak, 201 MiB against peaks of 115 to 156 MiB recorded, was 4 MiB over their median
plus the 64 MiB slack; harvest is now judged against its limit only, so the case would fail on the
tally and the mixing alone. The lane took 20 minutes with the stack start.

Before these rules:

Two runs of the plurality lane, one after the other on a 16-CPU development host shared with
other work (Intel Xeon Platinum 8581C, about 9,400 to 9,950 signatures per second on one core and
88,000 to 97,000 on all), with debug binaries; the second was judged against the first. Before
the second run's judgement the key ceremony and the results documents had no tick of slack and the
documents' time ran to their `created_at`: with the rules above, the key ceremony is within, and the
documents' time is measured anew. The load's normalised values of the second run were discarded:
the rate on all cores fell 6.5% during that case.

| Metric | Run 1 | Run 2 | Run 2's verdict |
| --- | ---: | ---: | --- |
| `6000x2-8voters-60s/casts_per_second` | 39.5 | 41.6 | discarded (now judged: 6.5% is within the 10% bound) |
| `6000x2-8voters-60s/cast_p50_ms`, `cast_p99_ms` | 75, 122 | 79, 230 | discarded |
| `6000x2-8voters-60s/login_p50_ms` | 96 | 105 | discarded |
| `6000x2-8voters-60s/ballot_box_bytes_per_ballot` | 2,540 | 2,502 | within |
| `6000x2-8voters-60s/electoral_log_bytes_per_ballot` | 6,302 | 6,132 | within |
| `10000x10/tally_seconds` | 56.4 | 53.3 | within |
| `10000x10/tally_ms_per_ballot` | 5.64 | 5.33 | within (report only now) |
| `100000x10/voter_import_seconds` | 19.0 | 15.9 | within |
| `100000x10/key_ceremony_seconds` | 25.4 | 30.3 | slower (allowed 26.5; within one tick now) |
| `100000x10/ballot_box_fill_seconds` | 109 | 144 | slower (allowed 112) |
| `100000x10/ballot_box_bytes_per_ballot` | 2,159 | 2,152 | within |
| `100000x10/tally_seconds` | 245 | 249 | within |
| `100000x10/tally_ms_per_ballot` | 2.45 | 2.49 | within (report only now) |
| `100000x10/tally_marginal_ms_per_ballot` (computed from the two tallies) | 2.10 | 2.17 | |
| `100000x10/bulletin_board_bytes_per_ballot` | 769 | 769 | within |
| `100000x10/mixing_ms_per_ballot` | 1.39 | 1.35 | within |
| `100000x10/decryption_ms_per_ballot` | not seen | not seen | |
| `100000x10/results_ms_per_ballot` | 0.238 | 0.230 | within |
| `100000x10/peak_memory_windmill` | 897 | 998 | slower (allowed 987; within now: judged against its limit only) |
| `100000x10/peak_memory_trustee1`, `trustee2` | 264, 228 | 233, 208 | within |
| `100000x10/peak_memory_harvest` | 115 | 156 | within |
| `100000x10/peak_memory_postgres` | 1,637 | 922 | within |
| `100000x10/peak_memory_postgres_b4v6` | 51 | 54 | within |
| `100000x10/peak_memory_keycloak` | 1,468 | 1,504 | within |

OVCS's tally appends an execution when a board starts mixing and when every board has decrypted,
so its decryption is not seen apart from its mixing. The ballot box's fill was 32% slower in the
second run with the runner's rates unchanged before and after the case: the fill runs on the
uncapped services, which other work on a shared host slows, and a CI runner is the better judge.
The lane took 16 minutes of Robot time after a 74-second stack start (smoke case 108 s, load 170 s,
10,000-ballot tally 157 s, 100,000-ballot tally 519 s).

A third run, judged against the first two with the rules above, passed every value: the 100,000
tally 233 s (allowed 271), its import 19.0 s, the key ceremony 23.3 s (allowed 42.8 with the tick),
the fill 137 s (allowed 153, widened by the two runs' spread), mixing 1.26 and results 0.234 ms per
ballot, the same bytes per ballot, and every peak memory within (Windmill 807 MiB). The results
documents were seen 22.6 seconds after the tally's success (21.1 at 10,000 ballots), about one
tick of the beat that starts the post-tally task; that first value has no baseline. The load case
and the 10,000-ballot case were discarded: the runner's rates moved by 24% and 5.4% during them.

### Harness tools

The runner, the workflow and the checks call the harness tools as step-robot subcommands
(`packages/step-robot/src/tools/`); `step-robot TOOL --help` lists a tool's options.

| Subcommand | What it does |
| --- | --- |
| `select` | Fails a selection that chose no case (naming the closest case names); with `--plan`, the CI shards a request selects |
| `product` | The product line this checkout tests; with `--exclude`, the `product:` tag every lane leaves out |
| `check-harness` | The stack-free checks: tags, shard partition, workflow derivation, Bash 3.2, workspaces, formatting |
| `coverage` | The coverage report and its strict gate |
| `scan-artifacts` | Refuses to publish results that hold credentials, tokens, keys or ballot openings |
| `withheld-summary` | The scrubbed summary of a shard whose report the scan withheld |
| `image-plan` | Which images a run builds, reuses or pulls, from `docker compose config --format json` |
| `retry` | Repeats an image pull only after a transient registry error |
| `background-seed` | Resolves and records the seed of the seeded background suites |
| `benchmark-keys` | The benchmark keys the plurality lane can record; with `--check`, fails on any other (a dispatch's `accept_benchmark_keys`) |
| `tree-tag` | The portal image tag of `STEP_E2E_IMAGE_TAG=tree` |
| `plan-configurations` | The configuration plan of [the batteries](./election-configuration-batteries.md) |
| `credential-issuer` | The stack's test voter credential issuer (a Compose service) |

## Continuous integration

The Robot workflows run only in `sequentech/step`. Ordinary Step CI is independent.

- **PR smoke.** On this product line, only [#4996](https://github.com/sequentech/step/pull/4996)
  from `feat/meta-11877-robot-election/ovcs` into `ovcs` can run the smoke job.
  It checks relevant changes to the harness, runner, Explorer and build files. It
  verifies anonymous access to the locked revision, shell syntax, Rust formatting
  and Explorer reports. Forks and other PRs are excluded even when the base matches.
- **Product pushes.** Matching changes on the `ovcs` branch
  run the plurality benchmark. PR heads and tags cannot start the battery.
- **Off-hours runs.** Only `main` holds the scheduler. It targets `release/10.1` at
  02:17 UTC and `ovcs` at 03:17 UTC. Before dispatch it checks the product marker,
  workflow, adapter lockfile and suite directory on the target. The product workflow
  uses its run ID as the seed and runs every browser case with 100 extra core
  elections and two more stack elections.
- **Manual runs.** After both product workflows and the scheduler are installed,
  choose the target explicitly. To request the full nightly settings for this product,
  use `gh workflow run robot-election.yml --ref main -f target=ovcs`. A direct
  dispatch with product-specific filters must use the `ovcs` branch.
  The scheduler uses GitHub's built-in token to read Step files and dispatch the run.

Until the scheduler exists on `main`, check the full selection locally with
`scripts/e2e/run.sh --suite battery --dry-run-only --nightly`.

The coverage job adds every full run (no lane, path or tag filter, every browser combination) to the
Explorer's history of full runs, one entry per attempt, so a test that fails and then passes on a
re-run shows as flaky. A full dispatch on `ovcs` saves it, under a cache key of its run and attempt. A history that
cannot be read is never replaced: the job warns, says in its summary that the run was not added,
and does not save. Each lane and the history record the commit under test (`STEP_E2E_COMMIT`).

| Job | What it does |
| --- | --- |
| `tools` | Builds step-robot, which runs the harness tools of the plan, build and coverage jobs |
| `plan` | Reads the shard plan `scripts/e2e/battery-shards.json` with `step-robot select` and writes the matrix and the expected shards |
| `checks` | The Explorer tests, step-robot's tests (its harness tools and the planning tests included), a step-robot dry run that requires every keyword to be ported, the runner's safety tests and a dry run |
| `build` | Builds step-robot, the native tools, the binaries and the images once and uploads them |
| `battery` | One job per shard, each with its own stack from the build job's images and binaries |
| `embeds` | Builds the voting-portal and admin-portal embeds the Explorer frames for a test's ballot, event and tally |
| `coverage` | Checks the expected reports and strict coverage across the shards, including when a dependency fails, and publishes one Election Test Explorer for every shard, with its evidence, the embeds, the run's coverage and the history of full runs |

The shard plan is the only list of shards: the matrix, the coverage job's expected shards and
`step-robot check-harness` all read it. `step-robot check-harness` fails unless every lane-tagged
case runs in exactly one shard and every shard selects a case.

| Shard | Lane | Paths |
| --- | --- | --- |
| `core` | core | whole battery |
| `plurality` | plurality | `plurality.robot`: 1,000 registered voters, and the benchmarks |
| `stack-access`, `stack-ballot`, `stack-election`, `stack-event`, `stack-tally` | stack | the family directory |
| `browser-admin`, `browser-event` | browser | the family directory |
| `browser-portal-layout` | browser | `portal/ballot-layout.robot` |
| `browser-portal-voter` | browser | the other `portal/` suites |

The coverage job runs `step-robot coverage --strict --require-integration --require-lanes core,stack,browser`.
It fails when a planned shard sent no report, when the shards together ran no case, or when the
plurality shard did not record 1,000 voters. A dispatch may name lanes, paths and filters; it then
runs only the matching shards, and coverage only reports.

Only image pulls are retried, with five attempts and a jitter seeded by the shard name. Robot runs,
cases and coverage are never retried, and no shard continues after an error. Each shard uploads
`robot-election-shard-<name>` with its Robot output, the service states and the seed; the coverage
job uploads `robot-election-coverage`. A report that might contain a secret or a token is withheld,
and only a summary of the refusal is uploaded.
