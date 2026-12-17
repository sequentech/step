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
| plurality | none (`scripts/e2e/robot/plurality.robot`) | The backend E2E stack | The five-ballot plurality election and the benchmarks: votes per second, and 10,000- and 100,000-ballot tallies |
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
   `node packages/election-test-explorer/index.mjs serve <output dir>/robot`. Each lane's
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
node packages/election-test-explorer/index.mjs serve <output dir>/robot --embeds .cache/explorer-embeds
```

The Explorer also lists every tag with its count, suggests tags, suites and files as you search
(`tag:`, `suite:` and `file:` terms combine), and explains a failure: the step that failed, the
error, expected against actual, and what such an error usually means.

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
to two CPUs and 6 GiB and each trustee to one CPU and 4 GiB, gives every other service whose memory
is judged a fixed limit (`harvest` 1 GiB, `keycloak` 4 GiB, `postgres` 6 GiB, `postgres-b4v6` 1 GiB)
and Keycloak a fixed heap (`JAVA_OPTS_KC_HEAP=-Xms1g -Xmx2g`; `kc.sh` otherwise sizes it at 70% of
the container's memory, or of the host's without a limit), sets Windmill's database pools to
eight connections (their default is two per CPU, too few for the import), gives the driver the
database settings `duplicate-votes` needs, and names the stores the storage benchmarks size.

#### Metrics

A benchmark is keyed by product, shape and metric, for example
`ovcs/100000x10/tally_seconds`; values of other keys are never compared. The shape is the
electorate and the areas, and for the load its voters at a time and measured seconds
(`6000x2-8voters-60s`).

| Metric | Case | Unit | Better | Kind | Tolerance |
| --- | --- | --- | --- | --- | --- |
| `casts_per_second`: accepted casts completed in the window, per second | load | ballots/s | higher | normalised, all cores | 15%, up to 30% |
| `cast_p50_ms`, `cast_p99_ms`: `InsertCastVote`'s latency | load | ms | lower | normalised, all cores | 15%, up to 30% |
| `login_p50_ms`: the voter's sign-in | load | ms | lower | normalised, all cores | report only |
| `voter_import_seconds`: `import-voters` | 100,000 | s | lower | normalised, all cores | 10%, up to 20% |
| `ballot_box_fill_seconds`: the portal casts and the copies | 100,000 | s | lower | normalised, all cores | 10%, up to 20% |
| `key_ceremony_seconds`: start to success | 100,000 | s | lower | normalised, one core | 10%, up to 20%, and at least one tick |
| `tally_seconds`: `start-tally` to success | 10,000 and 100,000 | s | lower | normalised, one core | 10%, up to 20%, and at least one tick |
| `tally_ms_per_ballot` | 10,000 and 100,000 | ms | lower | normalised, one core | report only at 10,000; at 100,000 at most 1.3 times the 10,000 tally's of the same run |
| `mixing_ms_per_ballot`, `decryption_ms_per_ballot`, `results_ms_per_ballot` | 100,000 | ms | lower | normalised, one core | 10%, up to 20%, and at least one tick |
| `results_documents_seconds`: from the tally's success to the results PDFs' archive | 100,000 | s | lower | normalised, one core | 10%, up to 20%, and at least one tick |
| `ballot_box_bytes_per_ballot` | load and 100,000 | B | lower | absolute | 2%, up to 5% |
| `electoral_log_bytes_per_ballot` | load | B | lower | absolute | 2%, up to 5% |
| `bulletin_board_bytes_per_ballot`: the tally's growth | 100,000 | B | lower | absolute | 2%, up to 5% |
| `peak_memory_<service>` | 100,000 | MiB | lower | absolute | the memory rule below |

A value fails when it is worse than the median of its key's recorded values by more than the
tolerance. The recorded values' own spread widens the tolerance, up to the second figure, so a
noisy history cannot fail a run as good as the runs it holds and one bad recorded run cannot hide a
large change. Each key keeps its last five values. A first value has no baseline and passes. The key ceremony, the tally, its phases and the
results documents advance when Windmill's beat reviews the boards, every 15 seconds by default on
both lines (`review_boards_interval`), so their time moves by up to one tick with no change in the
work: they may exceed the median by one tick (15 seconds, or its share per ballot) even when that is
more than the tolerance.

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

Each rate is the fastest of five one-second rounds, since other work on the runner only slows a
round. Each case measures both rates before and after its work, and uses their mean. When either moved by
more than 5%, the runner's speed changed under the case: every normalised value of the case is
reported as `discarded`, neither judged nor recorded, and the run's `discarded` is true. Either rate
counts for every value, since other work that takes the runner's cores slows the CPU-capped services
too while one core's rate does not show it. The absolute values are still judged and recorded.

#### Memory

While the plurality lane runs, the run script samples every second the working set of
`windmill`, `trustee1`, `trustee2`, `harvest`, `postgres` (Hasura, the electoral log and the ballot box), `postgres-b4v6` (the bulletin board) and `keycloak`: the cgroup's `memory.current` less its inactive file cache, as `docker stats` shows it
(`scripts/e2e/sample-memory.sh`, into `benchmarks/memory.tsv` in the results). The driver has no
Docker access; the 100,000-ballot case reads the samples of its own window when it ends.
`memory.peak` is not used: it counts the file cache the kernel reclaims before any OOM kill, and
before Linux 6.12 it cannot be reset, so it cannot cover one case. A sample's interval can miss a
peak shorter than a second.

A service's peak fails when it exceeds 80% of the container's memory limit, with or without a
history, or when it exceeds its recorded median by more than 10% or 64 MiB, whichever is more.
Only a service with a memory limit is judged: without one its peak depends on the host's memory (a
release 10.1 run on a 58 GB host saw Keycloak's JVM reach 10.5 GB), so it is reported, recorded and
marked `report-only` in the table, whose note says why. The databases (`postgres`, `postgres-b4v6`,
`postgres-b3`, `immudb`) are judged against their limit only, their median shown but never failing:
with the default 128 MB of shared buffers PostgreSQL's working set is mostly the page cache it keeps
active, which moved by 700 MiB between two OVCS runs of the same work, and immudb's is mostly its
in-memory index and page cache (929 to 1,050 MiB in three release 10.1 runs). Each limit leaves the
peaks measured on both lines well under 80% of it. Any OOM
kill during the case fails it: `memory.events`' `oom_kill`, or a main process OOM-killed and the
container restarted (`docker inspect`'s `OOMKilled`).

#### Results

Each case rewrites `benchmarks/run.json` (the run's metrics, verdicts, allowances and the values
they were judged against, scaled to this runner), `benchmarks/history.json` (the history read plus
this run's values) and `benchmarks/summary.md` (a table of metric, value, allowance and verdict) in
the results directory. `STEP_ROBOT_BENCHMARK_HISTORY` names the history a run is judged against, a
path in the checkout.

In CI, a push to the base branch runs only the plurality shard, without the coverage and Explorer
jobs. When it reached a benchmark, it saves its history as the Actions cache
`benchmarks-<product>-<run id>`, and pull requests restore the newest one. A push that was worse is
recorded too, so a change that was merged becomes the baseline within three pushes; to accept an
intended change at once, delete the product's `benchmarks-` caches
(`gh cache delete --all --key benchmarks-<product>-`, or one by one from `gh cache list`). A newer
push waits for the running one instead of cancelling it. The job summary shows each shard's
benchmark table, and the shard's report carries `benchmarks/`. A cache nobody reads for seven days
expires; the next push records a new history.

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

Two runs of the plurality lane, one after the other on a 16-CPU development host shared with
other work (Intel Xeon Platinum 8581C, about 9,400 to 9,950 signatures per second on one core and
88,000 to 97,000 on all), with debug binaries; the second was judged against the first. Before
the second run's judgement the key ceremony and the results documents had no tick of slack and the
documents' time ran to their `created_at`: with the rules above, the key ceremony is within, and the
documents' time is measured anew. The load's normalised values of the second run were discarded:
the rate on all cores fell 6.5% during that case.

| Metric | Run 1 | Run 2 | Run 2's verdict |
| --- | ---: | ---: | --- |
| `6000x2-8voters-60s/casts_per_second` | 39.5 | 41.6 | discarded |
| `6000x2-8voters-60s/cast_p50_ms`, `cast_p99_ms` | 75, 122 | 79, 230 | discarded |
| `6000x2-8voters-60s/login_p50_ms` | 96 | 105 | discarded |
| `6000x2-8voters-60s/ballot_box_bytes_per_ballot` | 2,540 | 2,502 | within |
| `6000x2-8voters-60s/electoral_log_bytes_per_ballot` | 6,302 | 6,132 | within |
| `10000x10/tally_seconds` | 56.4 | 53.3 | within |
| `10000x10/tally_ms_per_ballot` | 5.64 | 5.33 | within |
| `100000x10/voter_import_seconds` | 19.0 | 15.9 | within |
| `100000x10/key_ceremony_seconds` | 25.4 | 30.3 | slower (allowed 26.5; within one tick now) |
| `100000x10/ballot_box_fill_seconds` | 109 | 144 | slower (allowed 112) |
| `100000x10/ballot_box_bytes_per_ballot` | 2,159 | 2,152 | within |
| `100000x10/tally_seconds` | 245 | 249 | within |
| `100000x10/tally_ms_per_ballot` | 2.45 | 2.49 | within (at most 1.3 times the 10,000 tally's) |
| `100000x10/bulletin_board_bytes_per_ballot` | 769 | 769 | within |
| `100000x10/mixing_ms_per_ballot` | 1.39 | 1.35 | within |
| `100000x10/decryption_ms_per_ballot` | not seen | not seen | |
| `100000x10/results_ms_per_ballot` | 0.238 | 0.230 | within |
| `100000x10/peak_memory_windmill` | 897 | 998 | slower (allowed 987) |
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
| `tree-tag` | The portal image tag of `STEP_E2E_IMAGE_TAG=tree` |
| `plan-configurations` | The configuration plan of [the batteries](./election-configuration-batteries.md) |
| `credential-issuer` | The stack's test voter credential issuer (a Compose service) |

## Continuous integration

`.github/workflows/robot-election.yml` runs on pull requests that touch the stack, the packages or
the harness, on manual dispatch, and nightly at 02:17 UTC with the run id as the background seed.
GitHub fires the nightly schedule only from the default branch's copy of the workflow. **The pull request run is the complete run**: every core,
plurality and stack case and every browser combination, with strict coverage. A push to `ovcs` that
touches the same paths runs only the plurality shard, to record the benchmarks' values (see
"Benchmarks" above); it takes effect once the workflow is on `ovcs`.

| Job | What it does |
| --- | --- |
| `tools` | Builds step-robot, which runs the harness tools of the plan, build and coverage jobs |
| `plan` | Reads the shard plan `scripts/e2e/battery-shards.json` with `step-robot select` and writes the matrix and the expected shards |
| `checks` | The Explorer tests, step-robot's tests (its harness tools and the planning tests included), a step-robot dry run that requires every keyword to be ported, the runner's safety tests and a dry run |
| `build` | Builds step-robot, the native tools, the binaries and the images once and uploads them |
| `battery` | One job per shard, each with its own stack from the build job's images and binaries |
| `embeds` | Builds the voting-portal and admin-portal embeds the Explorer frames for a test's ballot, event and tally |
| `coverage` | Checks the expected reports and strict coverage across the shards, including when a dependency fails, and publishes one Election Test Explorer for every shard, with its evidence and the embeds |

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
