---
title: Running the election configuration battery
---

<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

The configuration battery runs the release election with many configurations and checks what voters,
services and tallies actually do. The [test plan](./election-configuration-batteries.md) explains what
counts as a test. The [field index](./election-configuration-fields.md) is the list every run is measured
against.

## Tally cases with a separate product dependency

Two stack cases exercise a saved draw and a later revision to the first of two tied
seats. Their expected results depend on [Step #5127](https://github.com/sequentech/step/pull/5127).
The product change is under review in [Meta #16185](https://github.com/sequentech/meta/issues/16185).
It includes a migration and open policy questions about how a tied seat is resolved.
The battery keeps its original expectations. A dry run proves only that both cases
are selected and their keywords resolve.

To check selection, run this from the checkout root.

```bash
scripts/e2e/run.sh --suite robot --lanes stack --nightly --dry-run-only \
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
scripts/e2e/run.sh --suite robot --dry-run-only --nightly
```

The Docker build fetches the locked sources on the host into
`.cache/robot-election/runner-cargo`. The container compiles with `--frozen` and a read-only
checkout. CI fetches the locked sources before the frozen build. To upgrade, use the
same reviewed version and full commit ID on both products, regenerate the adapter lockfile,
then repeat the tests and dry runs.

## Lanes

Every case carries exactly one lane tag and one `layer:` tag. The layer names the evidence the case
produces, for example `layer:portal-behaviour` or `layer:import-persistence-publication-contract`.

Every lane runs with **step-robot** (`packages/step-robot`): it reads the `.robot` and
`.resource` files and implements Robot Framework's execution rules and the battery's keyword
libraries in Rust. No lane needs Robot Framework or Python. It writes Robot's `output.xml`
(schema 5) and Election Test Explorer data. The browser lane's keywords drive headless Chromium
through the shared Playwright client. The `portal-browser` service runs the Playwright server
in Microsoft's pinned Playwright image; it fetches `playwright-core` of the image's version from
npm when it starts.

| Lane | Tag | Needs | What runs |
| --- | --- | --- | --- |
| core | `lane-core` | step-robot and the cargo examples and binaries in `scripts/e2e/robot/battery/common/core-tools.txt` | Release crates (`sequent-core`, `velvet`) without services |
| plurality | none (`plurality.robot`) | The isolated stack | The original plurality election smoke test and the benchmarks: votes per second, and 10,000- and 100,000-ballot tallies |
| stack | `lane-stack` | The isolated Compose stack | Import, key ceremony, publication, casts and tally through `step-cli`, Hasura and harvest |
| browser | `lane-browser` | The stack and `.devcontainer/docker-compose-robot-portal.yml` | The release voting and admin portals in headless Chromium |

`scripts/e2e/run.sh` builds what the selected lanes need and runs them in order. The core lane runs before
the stack starts. The stack runs in its own Compose project. Each run uses a project name and an output
directory of its own, so it does not touch a developer stack.

## First start

1. Check free space on the filesystems that hold Docker's data and the results directory. MinIO
   refuses a write with `507 XMinioStorageFull` unless more than 1% of the filesystem stays free
   and the disk holds twice the object (1 GiB when its size is unknown), and Robot cannot finish
   its output without space. `run.sh` prints the free space and stops before a stack run and
   before each stack lane when there is less than `STEP_E2E_MIN_FREE_GB` (20 GB by default);
   below `STEP_E2E_WARN_FREE_GB` it only warns. `--build-only` only warns, below 10 GB by
   default. CI sets both per job: the build job only warns below 20 GB, and the shards fail below
   3 GB and warn below 15 GB, measured after the build job's images are loaded and their archives
   removed. The stack's object storage is a Compose volume of the run's own
   project, which `--down` and the normal teardown remove.
2. Prefer the core lane and a dry run first: `scripts/e2e/run.sh --suite robot --lanes core`. It
   needs no services. Before any lane runs, step-robot's dry run (`--dryrun --require-ported`)
   checks that every keyword the selected lanes reach is ported to Rust. The harness tools
   (selection, checks, image plans, coverage and the publication scan) are step-robot
   subcommands: `run.sh` uses `STEP_E2E_STEP_ROBOT`, else (with `--skip-build`) the step-robot in
   `STEP_E2E_BIN_DIR` when it runs on the host, else it builds `packages/rust-local-target/debug/step-robot`
   with cargo.
3. The browser lane runs on the portal overlay, `.devcontainer/docker-compose-robot-portal.yml`,
   which builds the release voting and admin portals and pulls a pinned Playwright image. When the
   browser lane is selected and `STEP_E2E_COMPOSE_OVERLAY` names no overlay, `run.sh` adds the
   portal overlay itself: a selected lane is never skipped. Every run whose lanes select no case
   fails, filtered or not, in the dry run as after the lanes, and so does a lane that writes no
   output. The browser lane opens the admin portal as
   `http://localhost:3002`, the origin the tenant's `admin-portal` client registers for every route;
   set `STEP_E2E_ADMIN_PORTAL_URL` to use another. Only that lane's driver gets this address: the
   services keep the `ADMIN_PORTAL_URL` of the environment file, which windmill uses to build event
   realms.
4. Read `results/coverage/coverage.md` under the results directory that `run.sh` prints at the
   start, and open every lane's stories, steps and failures in the
   [Election Test Explorer](https://github.com/sequentech/step/blob/release/10.1/packages/election-test-explorer/README.md):
   `node packages/election-test-explorer/index.mjs serve <results directory>`. Each lane's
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
node packages/election-test-explorer/index.mjs serve <results directory> --embeds .cache/explorer-embeds
```

On this branch the admin embed is `packages/admin-portal/embed.html` (`src/embed/`, protocol
`sequent.admin-preview` version 1) and the voter embed is `packages/voting-portal/embed.html`
(`src/embed/`, protocol `sequent.voter-preview` version 2): the voting portal's own
`PreviewPublicationEvent` screens, fed the document the framing window sends instead of a
fetched publication. Both build with Vite into one self-contained file that opens from `file://`.

The Explorer also lists every tag with its count, suggests tags, suites and files as you search
(`tag:`, `suite:` and `file:` terms combine), and explains a failure: the step that failed, the
error, expected against actual, what such an error usually means, and a link that opens the
download or portal view tab the failed step is about.

### Replaying a test, coverage, families, benchmarks and history

Every test in the Explorer shows the command that runs it again locally, with a copy button:
`scripts/e2e/run.sh --suite robot --lanes L --paths P --test 'NAME' --seed N`, with the lane, the
paths and the background seed of the run it came from (step-robot records the product, lane,
paths, commit and Actions run id in each lane's Explorer data). The name is a `--test` pattern that
matches only that test (`*`, `?` and `[` written `[*]`, `[?]` and `[[]`). A replayed browser case
runs with the portal overlay `run.sh` adds. A failed test's command is also in the failure panel and
in the CI job summary.

Served from the whole results directory, the Explorer adds views beside **Tests**:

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

Before each stack lane, `run.sh` also stops with the names of any service that is unhealthy,
restarting or exited with an error, rather than letting the cases fail one by one.

Each lane keeps its temporary files under one root inside the driver, `/tmp/step-e2e-<lane>`;
`run.sh` sets `TMPDIR` and `STEP_E2E_TMP_ROOT` to it. Case libraries use the built tools in place,
by path. step-cli keeps its session beside the path it was started from, so each session gets a
hard link of one shared copy, never another copy of the 73 MiB binary. The shared copy is
identified by its SHA-256, so two builds with the same size and time never share it. A lock beside
the shared copy makes a second process that needs it at the same moment wait for the first copy
rather than make another. Outside a
lane, for example when a library is used directly, the root is a private directory of the process
(mode 0700, random name) that is removed when the process exits. A case's session directory
is removed when the case ends, even when it fails. The lane guard listener (`--listener LaneGuard`,
built into step-robot) checks the free space before each suite. Below `STEP_E2E_SUITE_MIN_FREE_MB` (1024 by default) it stops the lane once, with
the free space and the size of the temporary root in the message, rather than letting every later
case fail with `No space left on device`. At lane end it prints the size of the temporary root and
removes it. Set `STEP_E2E_TMP_REPORT=suite` to print that size after every suite.

## Run it

```bash
# Everything, with the browser lane (all browser cases) on the portal overlay run.sh adds
scripts/e2e/run.sh --suite robot --nightly

# Core lane only: builds just step-robot and the cargo examples
scripts/e2e/run.sh --suite robot --lanes core

# Browser lane, every combination
scripts/e2e/run.sh --suite robot --lanes browser --nightly

# Check every lane's suites without Docker: step-robot's dry run (every keyword must be
# ported), the harness checks and a coverage report
scripts/e2e/run.sh --suite robot --dry-run-only
```

The harness tools run on the host's step-robot: the one `STEP_E2E_STEP_ROBOT` names, else (with
`--skip-build`) the step-robot in `STEP_E2E_BIN_DIR` when it runs on the host, else `run.sh` builds
`packages/rust-local-target/debug/step-robot` with cargo. A stack run checks the lanes with the step-robot it
built for the driver.

### Harness tools

`run.sh`, the workflow and the checks call the harness tools as step-robot subcommands
(`packages/step-robot/src/tools/`); `step-robot TOOL --help` lists a tool's options.

| Subcommand | What it does |
| --- | --- |
| `select` | Fails a selection that chose no case (naming the closest case names); with `--plan`, the CI shards a request selects |
| `product` | The product line this checkout tests; with `--exclude`, the `product:` tag every lane leaves out |
| `check-harness` | The stack-free checks: tags, shard partition, workflow derivation, Bash 3.2, workspaces, formatting, no Python under `scripts/e2e/robot` |
| `coverage` | The coverage report and its strict gate |
| `scan-artifacts` | Refuses to publish results that hold credentials, tokens, keys or ballot openings |
| `withheld-summary` | The scrubbed summary of a shard whose report the scan withheld |
| `image-plan` | Which images a run builds, reuses or pulls, from `docker compose config --format json` |
| `retry` | Repeats an image build or pull only after a transient registry error |
| `background-seed` | Resolves and records the seed of the seeded background suites |
| `benchmark-keys` | The benchmark keys the plurality lane can record; with `--check`, fails on any other (a dispatch's `accept_benchmark_keys`) |
| `tree-tag` | The image tag of a checkout: HEAD, plus a digest of uncommitted changes |
| `plan-configurations` | The configuration plan of [the batteries](./election-configuration-batteries.md) |

`--lanes` takes lane names separated by commas, without spaces (`--lanes core,stack`): a name with a
space, a newline or a capital is refused rather than dropped (only lowercase letters, digits,
dashes and commas pass). Without `--nightly` the browser lane runs only the cases tagged
`pr`. `--paths event,tally` limits the
core, stack and browser lanes to those battery directories; an entry may also name one suite file,
such as `portal/ballot-layout.robot`. `step-robot check-harness` fails unless every lane-tagged case lands
in exactly one CI shard that runs its lane. `--build-only` builds the images and
binaries and stops. `--include TAG`, `--exclude TAG` and `--test NAME` narrow every lane.
Several `--include` options select the union. `--test` and `--include` together select their
intersection. `--keep` leaves the stack running and prints the command that removes it,
`STEP_E2E_OUTPUT_DIR=<results> STEP_E2E_PROJECT=<name> STEP_E2E_STEP_ROBOT=<its step-robot>
scripts/e2e/run.sh --down`. `--down` checks the project's name first, then uses that step-robot,
or the one the kept run recorded in its results, or the image tag's, provided it has
`project-lock`. It runs the recorded one only when the record and the file it names are the user's
own and the file lies in this checkout's bin or cargo target directory: the driver container
mounts the results directory read-write. With none of them it takes the same project lock with
`flock(1)` (`scripts/e2e/flock-claim.sh`) and removes the stack all the same. It never builds
anything: without `flock(1)` either it prints what is missing and the commands that remove the
stack by hand (`docker compose --project-name <name> down --volumes --remove-orphans`).

`run.sh` and `build.sh` need Bash 3.2 or newer, so the Bash that ships with macOS works. CI rejects
Bash 4 syntax in either script with `step-robot check-harness`. The scripts also need Docker with
Compose v2 and git; no Python. step-robot holds the run's project lock (`step-robot project-lock`,
a private lock file per Compose project that `build.sh` and every process of the run inherit, the
memory sampler and the lane watchdog included, so a project stays claimed until the last of them
ends), and
the driver's step-robot bootstraps the stack (`step-robot bootstrap`: the super tenant, the
administrator's password and enrolment, the Braid trustees), writing `bootstrap.json`.

Images and staged binaries are tagged with the HEAD commit. With uncommitted changes the tag also
carries a digest of them (`<commit>-dirty-<digest>`), so two worktrees with different edits never
share an image.

## Replay one case

Run one case by its full name. In the core lane:

```bash
cargo build --locked --manifest-path packages/step-robot/Cargo.toml --target-dir packages/rust-local-target
STEP_E2E_BIN_DIR=<directory with battery_rules, battery_audit_ballot and velvet> \
packages/rust-local-target/debug/step-robot \
  --test "F01 Velvet counts plurality, areas side by side, weight 1, PAPER count still pending" \
  --outputdir "$SCRATCH/out" --explorer "$SCRATCH/out/explorer" scripts/e2e/robot/battery
```

On the stack:

```bash
scripts/e2e/run.sh --suite robot --lanes stack \
  --test "A1 One ballot, online, no grace: the change to Bob is refused, the late ballot finds voting closed, one ballot stored"
```

A run filtered with `--test` or `--include` that selects no case in any lane fails. The message
quotes the filter as typed and lists the closest case names or tags, so a misspelt or badly quoted
name does not pass with nothing run. A lane that selects nothing is fine while another lane ran a
case, and unfiltered runs are unchanged.

The original plurality smoke test, with a census of 1,000 eligible voters of whom the same five
cast (`STEP_ROBOT_ELECTORATE`, 5 by default; the `plurality` shard sets 1000):

```bash
STEP_ROBOT_ELECTORATE=1000 scripts/e2e/run.sh --suite robot --lanes plurality \
  --test "Five ballots elect two council members"
```

### Seeded backgrounds

Two suites draw a background of settings from a seed. One is the core ballot backgrounds
(`ballot/ballot-backgrounds.robot`, tag `family:ballot-background`). The other is the stack case "A
seeded background of five area settings leaves the mayoral tally unchanged"
(`tally/background_stack.robot`, in the `stack-tally` shard). Both read the Robot variable
`BACKGROUND_SEED`.

`run.sh` takes the seed from `--seed N`, else from `STEP_ROBOT_BACKGROUND_SEED`, else 1. It passes
the seed to every lane as `--variable BACKGROUND_SEED:N` and as the suite metadata "Background seed",
and prints it in each lane's log. It also writes it to `background-seed.json` in the results
directory, which is part of the uploaded artifact, together with the commands that replay it. To
replay a seed from a clean checkout:

```bash
scripts/e2e/run.sh --suite robot --lanes stack --paths tally --seed 24751 --test "A seeded background of five area settings leaves the mayoral tally unchanged"
scripts/e2e/run.sh --suite robot --lanes core --paths ballot --seed 24751 --include family:ballot-background
```

A manual run accepts a seed. Without one, CI uses the run ID. To replay a run locally,
use the recorded seed with `--seed`.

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
  the same as the background seed: `--seed N`, else `STEP_ROBOT_BACKGROUND_SEED`, else 1). A scheduled run adds 100 seeds
  derived from the run id (`STEP_ROBOT_RANDOM_EXTRA_SEEDS`); see "Which triggers run" below for
  when a schedule fires on this line.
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
scripts/e2e/run.sh --suite robot --lanes core --paths tally/random_elections.robot --seed 33 \
    --test "Velvet counts the random election of RANDOM_SEED as the reference does"
```

When a seed of a scheduled or local run fails, draw its election file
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
memory is judged a fixed limit (`harvest` 512 MiB, `keycloak` 3 GiB, `postgres` 1.5 GiB,
`postgres-b3` 512 MiB, `immudb` 1.75 GiB) and Keycloak a fixed heap
(`JAVA_OPTS_KC_HEAP=-Xms512m -Xmx1536m`; `kc.sh` otherwise sizes it at 70% of the container's
memory, or of the host's without a limit), sets Windmill's database pools to eight connections
(their default is two per CPU, too few for the import), gives the driver the database settings
`duplicate-votes` needs, and names the stores the storage benchmarks size. The limits add up to
11.25 GiB, so they fit GitHub's standard runner for a public repository (`ubuntu-24.04`: 4 CPUs,
16 GB) with room for the services without one and the runner itself;
`packages/step-robot/tests/harness_tools.rs` keeps the sum at most 12 GiB and checks that every
sampled service has a limit.

#### Metrics

A benchmark is keyed by product, shape and metric, for example
`release-10.1/100000x10/tally_seconds`; values of other keys are never compared. The shape is the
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
| `results_documents_seconds`: from the tally's success to the results PDFs' archive | 100,000 | s | lower | normalised, one core | 10%, up to 20%, and at least one tick (release 10.1 stores them before the tally reports success: not recorded) |
| `ballot_box_bytes_per_ballot` | load | B | lower | absolute | report only |
| `ballot_box_bytes_per_ballot` | 100,000 | B | lower | absolute | 2%, up to 5% |
| `bulletin_board_bytes_per_ballot`: the tally's growth | 100,000 | B | lower | absolute | 2%, up to 5% |
| `peak_memory_<service>` | 100,000 | MiB | lower | absolute | the memory rule below |

Release 10.1 has no `electoral_log_bytes_per_ballot`: its electoral log is in immudb, which has no
tables to size.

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
(in brackets, with the whole difference credited, as before; release 10.1 sizes: 91.7 s, 333.5 s, 2.68 ms):

| Value | Same runner | Runner 10% faster | Runner 15% faster | Runner 20% faster |
| --- | --- | --- | --- | --- |
| `tally_seconds`, 100,000 ballots (334 s) | 10% | 10.6% (15.3%) | 11.0% (20.5%) | 11.5% (25.8%) |
| `tally_marginal_ms_per_ballot` (2.68 ms) | 13.3% | 14.6% (24.6%) | 15.3% (30.3%) | 15.9% (35.9%) |
| `tally_seconds`, 10,000 ballots (92 s) | 17.4% | 29.2% | 35.1% | 40.9% |
| A fixed overhead on each tally, in seconds (10,000 / 100,000 ballots) | 16.0 / 33.4 | 24.3 / 32.0 | 28.0 / 32.0 | 31.3 / 32.0 |

The last row is the largest fixed overhead (the same seconds added to every tally, whatever its
size) each tally lets through over its recorded runs scaled to this runner; the marginal cost, a
difference of the two, cancels it, so the smaller of the two is what passes every guard: 16 s on
the same runner and 31.3 s on one 20% faster, where a fixed 30 s passes. A fixed 30 s fails the
10,000-ballot tally on a runner up to about 18% faster (the shared rule's tests hold it on one 15%
faster at both lines' sizes). A credit smaller than one quantum would narrow this, at the cost of
failing a tick-bound time one tick late on a faster runner (the 45 s tally above).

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
fixed cost, so a tally whose time grows faster than its ballots shows there: with the run measured
below, 90.6 s for 10,000 ballots and 307 s for 100,000 give 2.40 ms per ballot.

Every case requires its values: the load its casts per second, latencies, sign-in and ballot box,
the 10,000 tally its time and time per ballot, the 100,000 tally its import, fill, key ceremony,
tally time, time per ballot, marginal cost, ballot box, bulletin board and one peak per limited
service sampled. A required value the case did not measure is `missing` and fails the case, with the
reason when the case knows it. The marginal cost needs the 10,000-ballot tally of the same run: when no 10,000-ballot case ran (a narrowed selection) it is not measured and the case says so in a warning; when that case ran and did not finish, failed, or had its tally unjudged, the marginal cost is `missing` and fails the 100,000-ballot case. The absences by design are declared, not missing: the tally's phases
(which fall between two executions when they are short), the results documents (release 10.1's
tally stores them before it reports success) and the electoral log. A case whose cast window
completed no cast fails, with no latency (none is measured, so none is recorded as 0).

The tally's phases come from the executions the tally session appends
(`sequent_backend.tally_session_execution`, each with its `created_at`). Release 10.1's executions carry each election's status (`status.elections_status[].status`:
`WAITING`, `MIXING`, `DECRYPTING`, `SUCCESS`), which turns to `DECRYPTING` as soon as one of its
batches decrypts. Mixing runs from the first execution in which the election mixes to the first in
which it decrypts; decryption from there to the first in which it succeeded; results from there to
the execution that names the results event. The precision is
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
board, the load's casts for the ballot box.

| Store | What counts |
| --- | --- |
| Ballot box | `sequent_backend.cast_vote` |
| Electoral log | Not measured: it is in immudb, which has no tables to size |
| Bulletin board | Every table of `postgres-b3`'s `b3` database |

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
`windmill`, `trustee1`, `trustee2`, `harvest`, `postgres`, `postgres-b3` (the bulletin board), `immudb` (the electoral log) and `keycloak`: the cgroup's `memory.current` less its inactive file cache, as `docker stats` shows it
(`scripts/e2e/sample-memory.sh`, into `benchmarks/memory.tsv` in the results directory, which
starts with one `# service` line per service and its memory limit). The driver has no Docker access; each benchmark case reads the samples of its own window when it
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
change moved and read their next values. A dispatch runs the whole battery (this line's workflow
has no input that selects a lane), so it takes as long as a full run. The recording runs of the base branch (its pushes and the
dispatches that reset the history or accept keys) share one concurrency group and run one at a time,
so a push in flight never saves its history over the dispatch's record, nor the dispatch over the
push's; GitHub keeps one run of the group pending, and a newer one cancels the pending one, so of
several queued pushes only the last records, and a dispatch cancelled while it waited must be
dispatched again.

```bash
gh workflow run robot-election.yml --ref release/10.1 \
  -f accept_benchmark_keys=release-10.1/10000x10/tally_seconds,release-10.1/100000x10/tally_seconds
```

Deleting the caches alone no longer resets the history: the shards would restore it from the
newest recording run's report (below).

A newer recording run never cancels the running one, which finishes and records its benchmarks;
GitHub keeps at most one more run of the group pending, so of several quick pushes the running one
and the last record. The job summary shows each shard's benchmark table, from the copy the secret scan passed,
and the shard's report carries `benchmarks/`. A cache nobody reads for seven days expires, and GitHub evicts the oldest caches past the
repository's limit. A shard that finds no cache takes the history from the newest report of a run on the base branch
that recorded one, within the 30 days reports are kept (`robot-election-10-1-shard-plurality`, whose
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
scripts/e2e/run.sh --suite robot --lanes plurality --test 'A hundred thousand*'
# Judged against a recorded history, e.g. an earlier run's
STEP_ROBOT_BENCHMARK_HISTORY=.cache/benchmarks/history.json scripts/e2e/run.sh --suite robot --lanes plurality --test '*recorded runs'
```

#### Measured

The latest run, with the rules and limits above, judged against the recorded runs of the run below
and the ones before it, on the same 16-CPU development host while other agents' work shared it
(debug binaries). Each wait is the whole stack's cores against the bound of one core:

| Case | Wait for the idle stack, before / after | Drift, one core / all cores | Result |
| --- | ---: | ---: | --- |
| Load | 0 s (0.41 cores) / 41 s (0.88, Windmill and immudb 0.40 each) | – / 2.4% | passed |
| 10,000 ballots | 0 s (0.09) / 0 s (0.66) | 1.5% / – | passed |
| 100,000 ballots | 0 s (0.25) / 0 s (0.79, Windmill 0.61) | 3.7% / – | passed |

Every judged value was within: the 10,000-ballot tally 91.5 s (allowed 96.7), the 100,000-ballot
tally 292 s (allowed 314), the key ceremony, the mixing and decryption per ballot, the stores'
bytes per ballot and every service's peak. Two earlier runs of these rules, with the base file's
RabbitMQ healthcheck, show why the overlay replaces it: RabbitMQ alone then took 0.45 to 0.83 of a
core throughout, and the idle stack measured 0.74 to 0.95. The first, with a bound of 0.75, failed
its load case as too noisy to judge (the all-core rate moved 15.2%, twice), as it should on a
shared host; the second failed the 100,000-ballot tally at 309 s against 308 allowed while other
work held the host's cores. No OOM kill, and no service went unsampled.

A run with the limits above and the rules before the idle check counted the whole stack, failed a
case that did not go idle or let only judged values fail on drift (calibrations on the idle stack, half the drift,
the 10% bound, Windmill judged against its limit, `keycloak` at 3 GiB with a 1,536 MiB heap),
judged against the three runs further below, on the same 16-CPU development host (debug binaries):

| Case | Wait for the idle stack, before / after | Drift, one core / all cores | Result |
| --- | ---: | ---: | --- |
| Load | 0 s (0.47 cores) / 37 s (0.59) | – / 3.4% | passed |
| 10,000 ballots | 0 s (0.07) / 0 s (0.64) | 0.6% / – | passed |
| 100,000 ballots | 0 s (0.07) / 0 s (0.58) | 0.1% / 0.6% | failed: the ballot box's bytes per ballot |

| Metric | Value | Allowed | Verdict |
| --- | ---: | ---: | --- |
| `6000x2-8voters-60s/casts_per_second` | 52.5 | – | no-baseline |
| `6000x2-8voters-60s/cast_p50_ms`, `cast_p99_ms` | 51, 84 | – | no-baseline, report-only |
| `6000x2-8voters-60s/login_p50_ms` | 103 | – | report-only |
| `6000x2-8voters-60s/ballot_box_bytes_per_ballot` | 1,905 | – | report-only |
| `10000x10/tally_seconds` | 91.6 | – | no-baseline |
| `100000x10/voter_import_seconds`, `ballot_box_fill_seconds` | 19.0, 21.6 | – | report-only |
| `100000x10/key_ceremony_seconds` | 27.4 | – | no-baseline |
| `100000x10/tally_seconds` | 307 | – | no-baseline |
| `100000x10/tally_marginal_ms_per_ballot` | 2.39 | – | no-baseline |
| `100000x10/mixing_ms_per_ballot`, `decryption_ms_per_ballot` | 0.477, 2.05 | – | no-baseline |
| `100000x10/ballot_box_bytes_per_ballot` | 1,809 | 1,791 | slower |
| `100000x10/bulletin_board_bytes_per_ballot` | 868 | 885 | within |
| `100000x10/peak_memory_windmill` | 1,192 MiB | 2,048 (80% of 2.5 GiB) | within |
| `100000x10/peak_memory_trustee1`, `trustee2` | 182, 161 MiB | 242, 221 | within |
| `100000x10/peak_memory_harvest` | 74 MiB | 410 (80% of 512 MiB; then 145, against the recorded peaks) | within |
| `100000x10/peak_memory_postgres` | 519 MiB | 1,229 (80% of 1.5 GiB) | within |
| `100000x10/peak_memory_postgres_b3` | 165 MiB | 410 | within |
| `100000x10/peak_memory_immudb` | 741 MiB | 1,434 | within |
| `100000x10/peak_memory_keycloak` | 1,413 MiB | 2,458 (80% of 3 GiB) | within |

The host was quiet: every drift stayed under 4%, and the stack went idle at once except after the
load, whose casts kept it busy for 37 seconds (the idle levels are the seven limited services'; the
idle check now counts every container of the stack). Most normalised values have no baseline: the earlier
runs had most of them discarded for drift. The ballot box grew by 1,809 bytes per ballot against
1,751 to 1,763 recorded: release/10.1 since added an index on `cast_vote`'s Ballot ID for the public
"Locate your ballot" check (`hasura/migrations/backend-db/1796300000000_cast_vote_ballot_id_index`),
a real change the storage benchmark is meant to catch, which three recorded pushes make the new
baseline. The lane took 16 minutes with the stack start.

Before these rules:

Two runs of the plurality lane, the second judged against the first, on a 16-CPU development host shared with other work (Intel Xeon
Platinum 8581C, about 10,000 signatures per second on one core and 80,000 to 97,000 on all), with
debug binaries. The rate on all cores moved by more than 5% during the load case and during the
100,000-ballot case of both runs, so their values normalised by it were discarded; the values below
are the first run's measurements.

| Metric | Value |
| --- | ---: |
| `6000x2-8voters-60s/casts_per_second` | 51.8 |
| `6000x2-8voters-60s/cast_p50_ms`, `cast_p99_ms` | 52, 92 |
| `6000x2-8voters-60s/login_p50_ms` | 104 |
| `6000x2-8voters-60s/ballot_box_bytes_per_ballot` | 2,020 |
| `10000x10/tally_seconds` | 90.6 |
| `10000x10/tally_ms_per_ballot` | 9.06 |
| `100000x10/voter_import_seconds` | 19.0 |
| `100000x10/key_ceremony_seconds` | 28.4 |
| `100000x10/ballot_box_fill_seconds` | 21.7 |
| `100000x10/ballot_box_bytes_per_ballot` | 1,763 |
| `100000x10/tally_seconds` | 307 |
| `100000x10/tally_ms_per_ballot` | 3.07 (report only now) |
| `100000x10/tally_marginal_ms_per_ballot` (computed from the two tallies) | 2.40 |
| `100000x10/bulletin_board_bytes_per_ballot` | 868 |
| `100000x10/mixing_ms_per_ballot` | 0.477 |
| `100000x10/decryption_ms_per_ballot` | 2.05 |
| `100000x10/results_ms_per_ballot` | not seen |
| `100000x10/peak_memory_windmill` | 1,143 |
| `100000x10/peak_memory_trustee1`, `trustee2` | 165, 136 |
| `100000x10/peak_memory_harvest` | 132 |
| `100000x10/peak_memory_postgres` | 413 |
| `100000x10/peak_memory_postgres_b3` | 158 |
| `100000x10/peak_memory_immudb` | 982 |
| `100000x10/peak_memory_keycloak` | 6,391 |

Release 10.1's last execution both reports the election decrypted and names the results, so the
results phase is not seen apart from the decryption. The lane took 14 minutes of Robot time after the stack start (smoke case 119 s,
load 141 s, 10,000-ballot tally 161 s, 100,000-ballot tally 406 s).

The second run was within its recorded run for the bytes per ballot (2,020 and 1,756), the key
ceremony (26.4 s), the 100,000-ballot tally (309 s, 3.09 ms per ballot), its mixing (0.479 ms) and
decryption (2.04 ms) per ballot, and the memory of Windmill, the trustees, harvest, immudb and
`postgres-b3`. It failed three values. Keycloak's peak was 10,568 MiB (allowed 7,030; it has no
memory limit and its JVM sizes its heap from the host's memory) and `postgres`'s 488 MiB (allowed
477, 64 MiB over the recorded 413). The 10,000-ballot tally took 106.6 s (allowed 106.5) while the
rate on all cores fell 12% and the rate on one core held: other work took the host's cores. Under
the rules above the tally is scaled by the one-core rate, which held, so that drift widens nothing
and fails nothing: the 10,000-ballot tally has no all-core value. With three recorded runs at a
median of 90.6 s it would be allowed one tick over, 105.6 s, and 106.6 s would be slower, as it was:
other work held the cores the capped services wait for, which the one-core calibration does not
see. In both tallies the results documents were already stored when first checked, right
after the tally's success: release 10.1's tally stores them before it reports success, so their
time is part of the tally's and is not recorded.

A third run with the overlay's fixed memory limits and Keycloak's fixed heap passed every value it
judged: Keycloak's peak was 1,701 MiB of its 4 GiB, `postgres`'s 380 MiB, and immudb's 1,050 MiB,
now judged against its limit; its normalised values were discarded for the runner's drift.

## Deterministic configuration tables

Configurations are never drawn at random during a run.

- **Plan.** `step-robot plan-configurations` derives the planned rows from
  `scripts/e2e/robot/planning/configuration-model.json`. The same model always gives the same rows
  and stable case IDs.

  ```bash
  step-robot plan-configurations --branch release/10.1 --format summary
  step-robot plan-configurations --branch release/10.1 --battery revotes --format stories
  step-robot plan-configurations --branch release/10.1 --format stories \
    --case revotes-449300371810
  ```

- **Five-property families.** Each family is a literal table in its `family.json`. These list factors,
  levels, rows with hand-written expected results, matched controls, four-corner interactions and
  refusals: `access/`, `ballot/`, `portal/` and `tally/` under `scripts/e2e/robot/battery/`. The coverage
  checker verifies that every feasible pair of levels appears in some row. It also checks that each
  matched control differs from its partner in exactly one factor. Rows whose expected result still
  needs a product decision are listed as `open_rules` and never count as coverage.
- **Seeded backgrounds.** The ballot background suite takes a seed. The default is 1, and the seed is
  shown in the suite metadata, case names and tags. Replay with another seed:

  ```bash
  packages/rust-local-target/debug/step-robot --variable BACKGROUND_SEED:4711 \
    --outputdir "$SCRATCH/out" scripts/e2e/robot/battery/ballot/ballot-backgrounds.robot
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
| `benchmark-keys` | The benchmark keys the plurality lane can record; with `--check`, fails on any other (a dispatch's `accept_benchmark_keys`) |
| `tree-tag` | The portal image tag of `STEP_E2E_IMAGE_TAG=tree` |
| `plan-configurations` | The configuration plan of [the batteries](./election-configuration-batteries.md) |
| `credential-issuer` | The stack's test voter credential issuer (a Compose service) |

## Continuous integration

The Robot workflows run only in `sequentech/step`. Ordinary Step CI is independent.

- **PR smoke.** On this product line, only [#4999](https://github.com/sequentech/step/pull/4999)
  from `feat/meta-11877-robot-election/release/10.1` into `release/10.1` can run the smoke job.
  It checks relevant changes to the harness, runner, Explorer and build files. It
  verifies anonymous access to the locked revision, shell syntax, Rust formatting
  and Explorer reports. Forks and other PRs are excluded even when the base matches.
- **Product pushes.** Matching changes on release branches matching `release/**` that carry this workflow
  run the plurality benchmark. PR heads and tags cannot start the battery.
- **Off-hours runs.** Only `main` holds the scheduler. It targets `release/10.1` at
  02:17 UTC and `ovcs` at 03:17 UTC. Before dispatch it checks the product marker,
  workflow, adapter lockfile and suite directory on the target. The product workflow
  uses its run ID as the seed and runs every browser case with 100 extra core
  elections and two more stack elections.
- **Manual runs.** After both product workflows and the scheduler are installed,
  choose the target explicitly. To request the full nightly settings for this product,
  use `gh workflow run robot-election.yml --ref main -f target=release/10.1`. A direct
  dispatch with product-specific filters must use release branches matching `release/**` that carry this workflow.
  The scheduler uses GitHub's built-in token to read Step files and dispatch the run.

Until the scheduler exists on `main`, check the full selection locally with
`scripts/e2e/run.sh --suite robot --dry-run-only --nightly`.

The work is too long for one hosted job, so the workflow splits it:

| Job | What it does |
| --- | --- |
| `tools` | Builds step-robot, which runs the harness tools of the plan, build and coverage jobs |
| `plan` | Selects the shards from the committed plan `scripts/e2e/battery-shards.json` with `step-robot select --plan`: the battery matrix and the coverage job's expected shards derive from it, and a shard that would select no case of this product is left out |
| `checks` | The Explorer tests, step-robot's tests (its harness tools, the planning tests and the checks of `run.sh`, the Compose overlays and this workflow included), a step-robot dry run of every lane that requires every keyword to be ported, and `run.sh --dry-run-only` with `step-robot check-harness` |
| `build` | Builds the service images, the release binaries, step-robot and the examples once, uploads them for the shards and saves the cargo cache |
| `battery` | Eight shards on separate runners, each with its own stack from the build job's images and binaries: `core`, `plurality`, `stack-event`, `stack-election-access-ballot`, `stack-tally`, `browser-admin-event`, `browser-portal-layout` and `browser-portal-voter` |
| `embeds` | Builds the voting-portal and admin-portal embeds the Explorer frames for a test's ballot, event and tally |
| `coverage` | Strict coverage over every shard's `output.xml`, and one Election Test Explorer for every shard, with its evidence, the embeds, the run's coverage and the history of full runs; runs even when a shard or the embeds failed, but not when the run was cancelled |

The `checks` job runs step-robot's tests (`cargo test --locked --manifest-path packages/step-robot/Cargo.toml --target-dir packages/rust-local-target`): its libraries, its
harness tools, the planning model and what `run.sh`, the Compose overlays and this workflow promise
(`packages/step-robot/tests/`). No Python or Robot Framework is installed, and
`step-robot check-harness` fails when a Python file or a pip requirements file appears under
`scripts/e2e/robot`. The tests run with `STEP_E2E_REQUIRE_TOOLS=1`, so a host tool they need fails
them instead of skipping them; among them, `run.sh`'s, the project lock's and the memory
sampler's check with a shell fake for Docker that every selected lane of `run.sh` runs, that a
selection of no case fails and that no Python runs (locally, from the checkout root:
`cargo test --locked --manifest-path packages/step-robot/Cargo.toml --target-dir packages/rust-local-target --test run_robot --test project_lock --test sample_memory`). The driver's
runtime image (`packages/Dockerfile.cargo-packages`) installs no Python either: it leaves out
`software-properties-common`, which nothing in it used and which brought `python3` in. The OVCS
branch's image still installs it, on purpose: its driver also runs OVCS's backend journeys, which
are Python. The two images differ there by design; do not align them.

The coverage job adds every run with every browser combination to the Explorer's history of full
runs, one entry per attempt, so a test that fails and then passes on a re-run shows as flaky. A full dispatch on
`release/10.1` saves it, under a cache key of its run and attempt. A history that cannot be read is
never replaced: the job warns, says in its summary that the run was not added, and does not save.
Each lane and the history record the commit under test (`STEP_E2E_COMMIT`).

Each shard gives its lane a budget (`STEP_E2E_LANE_MINUTES`). When the budget runs out, `run.sh` sends
SIGINT to the lane's step-robot inside its container. It stops
and still writes its output: the interrupted case and
every case it never reached are FAIL with "Execution terminated by signal", and strict coverage
reports them. The lane fails even when every case it ran passed, and its `explorer.json` says
`"interrupted": true`, so the Explorer's diff never reads that shard as whole, nor the benchmark
cases a stopped plurality lane never reached as removed. A lane that ended on its own as the budget
ran out (the interrupt found no container) does not fail for it. A `docker kill` that fails while the container still runs, or while
`docker inspect` cannot say whether it does, is retried: three attempts in all. When every attempt
fails, the container is killed outright and the lane fails; only a container Docker reports gone
ends the watchdog without a mark. The lane's end waits for an interrupt in flight, so a lane the
interrupt ended always fails. A container still running 15 minutes later is killed.

The build job uploads the binaries as the artifact `robot-election-10-1-binaries`, and every shard
downloads it and runs with `--skip-build`. The cargo cache only speeds up later build jobs: GitHub keeps
at most 10 GB of caches per repository and evicts the least recently used. A failed or evicted save
makes the next build job cold, but never a shard. A shard missing a binary stops with
`Missing <bin dir>/<binary>`.

Every image the stack builds downloads dependencies: Keycloak's extensions from Maven Central, the
runtime image's packages and JDK, immudb's Go modules, the PostgreSQL packages and the portals' yarn
packages. So the build job builds them once, under the commit as tag, with
`run.sh --build-only --save-images DIR`:

| Artifact | Images | Shards that load it |
| --- | --- | --- |
| `robot-election-10-1-stack-images` | runtime (harvest, windmill, trustees, driver), Keycloak, PostgreSQL, PostgreSQL for B3, MinIO setup, immudb | all eight |
| `robot-election-10-1-overlay-images` | voting portal, admin portal | the three browser shards |

Each shard loads its archives, deletes them, and runs with `--skip-images`. `run.sh` plans the images
with `step-robot image-plan` from the resolved Compose configuration: the services it starts and
every service they depend on, such as `postgres-volume-init`. It prints that plan: each service
builds its image (loaded from the build job in CI), reuses an image another service builds (the
runtime image of windmill, the trustees and the driver: never pulled), or runs a published image
(Hasura, RabbitMQ, MinIO, `alpine` for `postgres-volume-init`, the Playwright browser), which is
pulled once. `run.sh` checks that every built or reused image is present and stops with
`Missing image(s): <names>` otherwise; it never builds one itself, and it starts the stack with
`--no-build --pull never`. The base images of the builds, and Keycloak's extra build context, are
only needed while building, never on a shard.

The retry helper is `step-robot retry --attempts 3 --delays 30,90 -- COMMAND...`, from any
directory. It returns the command's own exit status.

Only those two fetching steps are retried: the image build and the pull of published images, through
`step-robot retry`. A failure is retried only when its error lines show a rate limit
(429), a 5xx answer, a reset connection or a timeout, and never when they show a missing artifact
(404), a refused login, a full disk or a compile error. There are three attempts, 30 and 90 seconds
apart (`STEP_E2E_FETCH_ATTEMPTS`, `STEP_E2E_FETCH_DELAYS`), and each attempt is logged with its
number. After the last attempt the step fails with the last error line, without URL user
information, query strings or tokens. Robot runs, scenarios and coverage are never retried.

The pull of published images can be given its own bound: `STEP_E2E_PULL_ATTEMPTS` and
`STEP_E2E_PULL_DELAYS` (by default the fetch values) and `STEP_E2E_PULL_JITTER`, at most that many
seconds added to every delay. The jitter is derived from `STEP_E2E_PULL_JITTER_SEED` (by default
the Compose project) through SHA-256, so a seed always waits the same and different seeds spread
out. In CI each shard pulls with five attempts, 30, 90, 180 and 300 seconds apart, plus a jitter of
up to 60 seconds seeded by the shard's name. That is at most 14 minutes of waiting, and only for a
transient failure; the build keeps three attempts. Locally nothing changes unless these are set.

The stack shards' times are measured: one local run of the whole stack lane (338 cases, 64.5
minutes of Robot time, at an earlier revision of the battery) gave each case's elapsed time, applied to the cases each shard
holds now. "Upper bound" counts every case that failed in that run at the time of its suite's
slowest passing case, since a failure can end early. The other times are estimates from the steps
each case runs. Every shard job adds the image builds and stack start (about 20 to 40 minutes) to
the time after the stack is up, and a hosted runner can be slower than the local machine.

| Job or shard | Cases | Time after the stack is up |
| --- | --- | --- |
| `build`, cold cache | none | estimated 2 to 4 hours; warm cache 10 to 20 minutes |
| `core` | 460 core cases | estimated 10 to 25 minutes, no stack |
| `plurality` | the plurality smoke test with 1,000 eligible voters, and the benchmarks: votes per second, and the 10,000- and 100,000-ballot tallies | estimated 5 to 10 minutes for the smoke test, plus about 12 measured for the benchmarks |
| `stack-event` | 243 stack cases, mostly import and read-back | measured 9.6 minutes, upper bound 27.9 |
| `stack-election-access-ballot` | 142 stack cases with key ceremonies, casts and tallies | measured 28.9 minutes for the 63 cases of that run, upper bound 36.3; the later cases unmeasured |
| `stack-tally` | 41 stack cases with ceremonies, sheets and tallies | measured 20.2 minutes for the 37 cases of that run, upper bound 21.7; the later cases unmeasured |
| `browser-admin-event` | 40 cases: 31 admin forms, 9 event branding | estimated 50 to 90 minutes |
| `browser-portal-layout` | 50 ballot layout cases (`portal/ballot-layout.robot`) | estimated about 167 minutes for 48 of them, unmeasured |
| `browser-portal-voter` | 33 voter portal cases: the family (8), its companions (4) and the ballot behaviour (21) (`portal/cast-dialogs.robot`, `portal/matched-companions.robot`, `portal/ballot-behaviour.robot`) | not estimated; unmeasured |

Shard jobs time out after 300 minutes and lanes stop after 200. Inside a shard, the steps that
record the seed, collect the reports and upload them run with `always()`. They also run after a
lane is interrupted or the job is cancelled at its timeout, which is when the logs matter most. The
`coverage` job runs with `!cancelled()`, after failed shards but not after a cancelled run, where it
would only report the missing shards.

The stories and their step-robot libraries are shared with the OVCS branch. `scripts/e2e/product`
names this branch's product, `release-10.1` (`STEP_E2E_PRODUCT` overrides it); a case only one product
supports carries `product:ovcs` or `product:release-10.1`. `run.sh` adds `--exclude product:ovcs` to
every lane, dry runs included, and passes `STEP_E2E_PRODUCT` to the driver; the `checks` job's
step-robot dry run, the plan job and `step-robot check-harness` leave out the same cases. The shard plan must
also place every OVCS case, since `step-robot check-harness` checks the partition for both products, which is
why `browser-portal-voter` lists the OVCS-only `portal/voter-options.robot`.

A green result from an older revision, or from a smoke test such as the plurality election alone,
says nothing about this revision's battery. Only this revision's workflow run, with its `coverage`
job passing, shows that every in-scope case passed.

### Which triggers run

GitHub needs the workflow on `main` for scheduling and manual dispatch. The
scheduler uses the repository Actions token to dispatch the product workflow.
It checks out no source and receives no runner credential. To replay a seed after
the workflow is registered on `main`, select the product branch explicitly.

```bash
gh workflow run robot-election.yml --ref release/10.1 -f browser_set=all -f background_seed=24751
```

Add `-f nightly=true` to include the extra random elections.

## Artifacts

Each shard uploads `robot-election-10-1-shard-<shard>` after scanning it for secrets. The
`coverage` job downloads only `robot-election-10-1-shard-*`, never the binaries or image archives. The `coverage` job
uploads `robot-election-10-1-coverage` and `election-test-explorer-battery-10.1`, one Election Test
Explorer for every shard, and links it in the run summary. A shard's artifact holds:

| Path | Content |
| --- | --- |
| `robot/core/`, `robot/plurality/`, `robot/stack/`, `robot/browser/` | `output.xml` of each lane |
| `robot/<lane>/explorer/explorer.json` | The lane's Election Test Explorer data |
| `robot/<lane>/evidence/<test id>/` | Evidence of a failed case and of one passing case per suite file: `evidence.json`, the event export without signing keys, tally results and reports, the electoral log, task logs and the portal views' data |
| `robot/browser/browser/*.png` | One screenshot per passing browser case |
| `robot/browser/browser/demo-PC-08/NN-*.png` | The demo story: one synthetic voter goes from the election list through the voting screen, review and the unfilled-positions dialog to the receipt |
| `coverage/coverage.md`, `coverage/coverage.json` | The shard's own report, without failing (in the coverage artifact: the strict report over all shards) |
| `services.txt`, `bootstrap.json`, `down.log` | Service states, bootstrap timings and teardown log |

Nothing else is uploaded: the shard copies exactly these files to a separate directory, reduces
`services.txt` and `down.log` to their Compose status lines, scans that directory and uploads it
only if the scan passes. The coverage job scans its report the same way. The secret scan is
`step-robot scan-artifacts`. It fails the upload if any file holds:

- a configured password or secret of at least eight characters, a JSON web token, a bearer header, a
  token response or a Keycloak session cookie;
- a configured value that is also a Compose service name (`trustee1`) or is shorter (`admin`) where a
  credential goes: after a password, secret or token key or flag, in URL user information, or in an
  `Authorization` header, Basic credentials included. Elsewhere such values are ordinary names;
- a downloaded auditable ballot, matched by file name or content, or a ballot `randomness` value;
- a file named like the bulletin boards' protocol manager keys (`export_protocol_manager_keys-*`).

It reads inside zip and tar archives, nested ones included, and inside SQLite databases, so an
evidence folder's event export and results database are scanned as well as its JSON.

When the scan refuses a shard's report, `step-robot withheld-summary` uploads in its place, under
the same artifact name, `withheld.md` and `withheld.json`. They list each case's name and status with
the first line of its failure message redacted, and each finding as the scanner rule and the file it
fired in, never the matched text. The summary is scanned too: if it is still refused, the reasons
and then the case names are left out, down to counts per lane and status. The coverage job then
fails with the withheld shard named, with its rules and files.

`run.sh` also scans the whole results directory at the end of a run. step-cli's output is redacted
before `step-cli.log` is written, and the failure messages and later parsing read only that
redacted form.

Logs use the default Robot log level. Command-line sessions and voter fixtures live in temporary
directories outside the output.

## Reading the coverage report

`step-robot coverage` reads the field index at run time. It keeps the rows
whose source marks `[10.1]`. The denominator is pinned at **225 rows in 34 scopes, with 97 finite
domains and 235 release levels**. If the index changes, the check fails in every mode until the pins
are reviewed. Evidence entries never form a denominator.

The coverage gate also checks the field index's levels against the Rust enums: the committed JSON
Schema of sequent-core's configuration types (`scripts/e2e/robot/battery/coverage/rust-enums/`,
written by the `battery_enum_schema` example and kept current by a core-lane case) gives each
enum's serialized variants. A variant without a documented level or an `unreachable` record, or a
level that names no variant, fails every mode, the dry run included. `enum-variants.json` gives the
state of each variant for each row that maps to the enum (runtime, refused, unreachable,
admin-only, storage-only or missing), and
`coverage.md` lists the levels covered only through the admin form or only by a storage read-back.
The coverage README (`scripts/e2e/robot/battery/coverage/README.md`) describes both.

Each evidence entry in `battery/*/evidence.json` names a Robot case. The case takes its verdict from
the lane outputs:

- `PASS`, `FAIL` or `SKIP` when the case ran.
- `NOT RUN` when no output holds the case. A dry-run output counts as `NOT RUN` too, because no
  keyword in it actually ran.
- `MISSING` when no such case exists.

The report puts each row and each finite level in one class:

| Class | Meaning |
| --- | --- |
| verified | An observed or read-back case passed |
| unreachable | Only a reason and its quoted code citation or named external system exist; never counted as verified |
| known defect | A failing case tagged `known-defect`: an ordinary functional defect, reported apart from coverage |
| failed, skipped, not run in scope | The case belongs to this run's lanes but did not pass |
| outside run scope | The case belongs to a lane or browser set this run did not include |
| missing case, no entry | The evidence names no existing case, or the row has no evidence |

Each row and each release level also gets its strongest evidence, once over every entry and once
over the entries whose case passed in this run:

| Evidence | Meaning |
| --- | --- |
| behaviour | An observed case of the portal, service, tally or core-library layer |
| admin authoring only | Only the admin portal's forms were observed |
| refusal only | Only an invalid value was refused, by the import (`refused: "<value>"`) or by the core library (`core-library refusal reason: "<value>"`, layer `core-library`); a valid level was never seen doing anything |
| read-back only | Only stored or published values were read back |

The integration account asks the same question of the stack and browser lanes only (cases tagged
`lane-stack` or `lane-browser`). A pass in the core lane never satisfies it, and a field's kind never
excuses it: output, derived and read-back values need their stack or browser read-back. The report
first gives the raw counts, rows out of 225 and release levels out of 235 with stack or browser
evidence. It then lists the inaccessible rows and levels and the remaining gaps by name, and shows
native (all lanes) and integration level counts in two columns.

A row or level is inaccessible only when an evidence entry marks it `unreachable` with a `reason`:

| Reason | Proof |
| --- | --- |
| `no-release-reader` | a quoted citation of the code in the rationale |
| `no-release-writer` | a quoted citation of the code in the rationale |
| `not-exposed-on-service-or-portal` | a quoted citation of the code in the rationale |
| `external-system-not-in-stack` | a `system` field from the fixed list: `telephony provider`, `SMS provider`, `email provider` |

Each citation quotes a line of the product's code by its repository path
(`` packages/sequent-core/src/ballot.rs `pub collapsible_lists: Option<String>` ``; see the
coverage README): the text must be there, once, and in code, not in a comment, a string, a test,
generated code or the harness's own sources. A `file:line` citation fails in any rationale. Any other
unreachable entry is a structural problem. With `--require-integration`, which the CI
coverage job sets, strict mode also fails for any row or level that is not inaccessible and has no
passing stack or browser case.

For each family file the report counts rows and factor-level pairs by the layer where their case
checks them: `core`, `service` or `portal`, from the row's `layer` field. Pairs that appear only in
open rules, and infeasible pairs, are counted separately and never as coverage.

File:line citations in evidence rationales and battery READMEs are pinned to the release/10.1
source the battery was first written against, unless the line names a commit. Many lines moved
when the branch merged the release tip `110a58a`.

Every case in the battery is named by an evidence or family entry, or listed with a reason in
`battery/coverage/supplementary.json`, for example a harness check or a cell of a full grid whose
family names the rows it needs. Anything else is a structural problem.

The report states the run scope: the lanes that ran and the browser set. With `--strict` the check fails
in any of these cases:

- no lane output was given, or a given output does not exist;
- an expected shard (`--expect-shard NAME=LANE[,LANE]` under `--shards-dir`) has no output for one of
  its lanes; the problem names the shard and the lane;
- a lane output is unreadable, for example cut off when its run died (the problem names the lane);
- a lane output holds no executed test;
- a required lane has no output;
- any case in a given output failed or skipped, whether or not a row needs it;
- an in-scope case, row, level or family member did not pass, including a required case that
  never ran;
- a case is neither referenced nor listed as supplementary, or an evidence or family file is
  malformed.

The CI coverage job expects the shards and lanes the plan job selected, the same list the battery
matrix runs. It also fails when any shard job did not succeed.

Local runs report without failing. Set `STEP_E2E_COVERAGE=strict` to get the CI behaviour.

## Who validated what

Record each validation with where it ran and who ran it. Keep these apart: a GitHub CI run, an agent
running locally in a task checkout, Codex on a developer's laptop, and a person running it themselves.

| Date | Commit | What ran | Where | Who | Result |
| --- | --- | --- | --- | --- | --- |
| | | | GitHub CI / task checkout / laptop | CI / agent / Codex / person | |
