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
state of each variant (runtime, refused, unreachable, admin-only, storage-only or missing), and
`coverage.md` lists the levels covered only through the admin form or only by a storage read-back.
The coverage README (`scripts/e2e/robot/battery/coverage/README.md`) describes both.

## Lanes

Every case carries exactly one lane tag and one `layer:` tag. Every lane runs with **step-robot**
(`packages/step-robot`): it reads the `.robot` and `.resource` files and implements Robot
Framework's execution rules and the battery's keyword libraries in Rust. No lane needs Robot
Framework or Python. The browser lane's keywords drive headless Chromium through step-robot's
own Playwright client. The `portal-browser` service runs the Playwright server in Microsoft's
pinned Playwright image; it fetches `playwright-core` of the image's version from npm when it
starts.

| Lane | Tag | Needs | What runs |
| --- | --- | --- | --- |
| core | `lane-core` | step-robot and the native tools listed in `scripts/e2e/robot/battery/common/core-tools.txt` | OVCS crates (`sequent-core`, `velvet`) without services |
| plurality | none (`scripts/e2e/robot/plurality.robot`) | The backend E2E stack | The five-ballot plurality election and the 100,000-ballot tally benchmark |
| stack | `lane-stack` | The backend E2E stack | Import, key ceremony, publication, casts and tally through `step-cli`, Hasura and harvest |
| browser | `lane-browser` | The stack and `.devcontainer/docker-compose-robot-portal.yml` | The OVCS voting and admin portals in headless Chromium |

`scripts/e2e/run-battery.sh` (also `scripts/e2e/run.sh --suite battery`) builds what the selected
lanes need and runs them in order. The core lane needs no services. The other lanes share one stack
that `scripts/e2e/run.sh --keep --bootstrap-only` starts in a Compose project of the run's own, under
its project lock, and that `scripts/e2e/run.sh --down` removes. A run never touches a developer stack
or another run's project.

## First start

1. Build step-robot and the native tools of the core lane once:
   `STEP_E2E_BINARIES=battery scripts/e2e/build.sh`. It builds only the examples and binaries in
   `core-tools.txt` into `.cache/backend-e2e/bin`.
2. Check the suites without Docker: `scripts/e2e/run-battery.sh --dry-run-only`. It runs
   step-robot's dry run per lane, `step-robot check-harness` and a coverage report, and fails when
   the selection picks no case. The harness tools are step-robot subcommands: the runner uses
   `STEP_E2E_STEP_ROBOT`, else (with `--skip-build`) the step-robot in `STEP_E2E_BIN_DIR` when it
   runs on the host, else it builds `packages/target/debug/step-robot` with cargo.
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
  enum are covered at runtime, only through the admin portal, only in storage, refused,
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
not as new or removed.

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

# The plurality lane as CI runs it: that election and the tally benchmark
STEP_ROBOT_ELECTORATE=1000 scripts/e2e/run-battery.sh --lanes plurality
```

`--paths event,tally` limits the core, stack and browser lanes to those battery directories; an
entry may also name one suite file, such as `portal/ballot-layout.robot`. `--include TAG`,
`--exclude TAG` and `--test NAME` narrow every lane. A selection that picks no case fails, in the
dry run and after the run. `--skip-images` and `--skip-build` reuse what an earlier run built.
`--build-only` builds and stops. `--keep` leaves the stack running; remove it with
`STEP_E2E_PROJECT=<name> scripts/e2e/run-battery.sh --down`.

`STEP_E2E_IMAGE_TAG` tags the two portal images: `local` by default, any name, or `tree` for the
HEAD commit plus a digest of uncommitted changes, so two worktrees never share a portal image.
`STEP_E2E_BATTERY_COVERAGE=strict` makes the coverage gate fail the run.

Hasura reads the signing keys from `certs.json` in MinIO. `AWS_S3_JWKS_CACHE_POLICY` in
`.devcontainer/.env.development` is `max-age=1`, so the published key set expires from the cache after one second. An exported value wins over the file.

### Seeded backgrounds

Two suites draw a background of settings from a seed: `ballot/ballot-backgrounds.robot` (tag
`family:ballot-background`) and the stack case in `tally/background_stack.robot`. The runner takes
the seed from `--seed N`, else `STEP_ROBOT_BACKGROUND_SEED`, else 1, and writes it with the replay
commands to `background-seed.json` in the output directory.

The public checks require only STEP. Two CI shards (`stack-tally` and `browser-portal-voter`)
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
  areas included) and the instant-runoff rounds with the reference. It runs one election on pull
  requests and three nightly (`STEP_ROBOT_RANDOM_STACK_SEEDS`), and a second case runs the
  `stack` elections of `tally/random-seeds.json` on every run.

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
- The stack lane lets velvet draw its seed. Windmill pauses a tally whose contest has a tie left to
  an external procedure until an administrator resolves it, so the stack runs such an election
  with its ties settled by lot; a tie in an area's breakdown does not pause it and stays pending.

The regression elections `seed-527653222699-tie-by-lot.json` and
`seed-161-pending-external-tie.json` hold a full tie by lot and a full tie left to an external
procedure. Before velvet recorded its lots, mark-winners elected the first name among tied counts,
and these elections failed, as did the fixed seeds 30, 102, 161 and 197 on OVCS whenever the lot
drew another candidate.

### Tally benchmark

`plurality.robot` also holds the tally benchmark, "A hundred thousand ballots in ten areas are
tallied no slower than the recorded runs" (tag `benchmark`). It imports 100,000 voters in ten areas
of one two-seat contest. In every area four voters cast through the voting portal, and `step-cli
step duplicate-votes --ballot-id ID --username-prefix PREFIX --offset N --num-votes M` copies each
of their ballots to the next voters of the area, in username order, through the ballot box's own
code. The tally must give Alice 70,000, Bob 60,000 and Carol 40,000.

Every plurality run applies `.devcontainer/docker-compose-robot-benchmark.yml`. It limits Windmill
to two CPUs and each trustee to one, sets Windmill's database pools to eight connections (their
default is two per CPU, too few for the import), and gives the driver the database settings
`duplicate-votes` needs.

The case times the tally from `start-tally` to its success, then measures the runner: Ed25519
signatures per second on one core. A run's work is its time multiplied by that rate, about the same
on any runner for the same code. `STEP_ROBOT_TALLY_BASELINE` names a history of recorded runs, a
path in the checkout. The case fails when its work exceeds their median by more than 10%, or by
their own spread when that is wider, up to 20%. Only runs of the same benchmark count: same product,
electorate, areas and ballots. With no such run it passes and reports its time. Each run writes
`tally-benchmark/run.json` and `tally-benchmark/history.json` (the history with this run, five runs
per benchmark) to the results directory.

In CI, a push to the base branch runs only the plurality shard, without the coverage and Explorer
jobs. When it reached the benchmark, it saves its history as the Actions cache
`tally-benchmark-<product>-<run id>`, and pull requests restore the newest one. A push that was
slower is recorded too, so a slowdown that was merged becomes the baseline within three pushes; to
accept it at once, delete the product's `tally-benchmark-` caches (`gh cache delete`). A newer push
waits for the running one instead of cancelling it. The job summary shows each run's time. A cache
nobody reads for seven days expires; the next push records a new history.

Measured on a 16-CPU development host on 16 December 2026, both products' debug builds, under the
limits above:

| Step | OVCS | 10.1 |
| --- | --- | --- |
| Import of 100,000 voters in ten areas | 55 s | 48 s |
| 100,000 ballots into the ballot box | 109 s | 24 s |
| Tally | 231 s | 334 s |
| Whole case | about 7 minutes | about 7.5 minutes |

The census arrives with each voter's password already hashed, with one PBKDF2 round
(`fixtures::write_prehashed_rows`): the import's own 27,500 rounds per voter take hours in a debug
build. Only the forty voters who cast through the portal ever sign in.

```bash
scripts/e2e/run-battery.sh --lanes plurality --test 'A hundred thousand*'
# Compare with a recorded history
STEP_ROBOT_TALLY_BASELINE=.cache/tally-benchmark/history.json scripts/e2e/run-battery.sh --lanes plurality --test 'A hundred thousand*'
```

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
| `tree-tag` | The portal image tag of `STEP_E2E_IMAGE_TAG=tree` |
| `plan-configurations` | The configuration plan of [the batteries](./election-configuration-batteries.md) |
| `credential-issuer` | The stack's test voter credential issuer (a Compose service) |

## Continuous integration

`.github/workflows/robot-election.yml` runs on pull requests that touch the stack, the packages or
the harness. Its nightly schedule (02:17 UTC, with the run id as the background seed and the random
elections' seed; see "Random elections" above) and its manual
dispatch work only on the repository's default branch, `main`: GitHub fires a schedule only on the
default branch and offers a dispatch only for a workflow the default branch has. On `ovcs` the
schedule never fires. Both triggers stay in the workflow for when it reaches `main`; until then, run
the whole battery with a new seed locally with `--seed`. **The pull request run is the complete run**: every core,
plurality and stack case and every browser combination, with strict coverage. A push to `ovcs` that
touches the same paths runs only the plurality shard, to record the tally benchmark's time (see
"Tally benchmark" above); it takes effect once the workflow is on `ovcs`. Pushes have a
concurrency group of their own, so no other run on `ovcs` cancels one.

The coverage job adds every full run (no lane, path or tag filter, every browser combination) to the
Explorer's history of full runs, one entry per attempt, so a test that fails and then passes on a
re-run shows as flaky. Pull requests only read the history; a full dispatch (or, once the workflow is
on `main`, the schedule) on `ovcs` saves it, under a cache key of its run and attempt. A history that
cannot be read is never replaced: the job warns, says in its summary that the run was not added,
and does not save. Each lane records the commit under test, a pull request's head rather than its
merge commit (`STEP_E2E_COMMIT`), as the history does.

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
| `plurality` | plurality | `plurality.robot`: 1,000 registered voters, and the 100,000-ballot tally benchmark |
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
