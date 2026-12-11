---
title: Running the election configuration battery
---

<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

The configuration battery runs the release election with many configurations and checks what voters,
services and tallies actually do. The [test plan](./election-configuration-batteries.md) explains what
counts as a test. The [field index](./election-configuration-fields.md) is the list every run is measured
against.

## Lanes

Every Robot case carries exactly one lane tag and one `layer:` tag. The layer names the evidence the case
produces, for example `layer:portal-behaviour` or `layer:import-persistence-publication-contract`.

| Lane | Tag | Needs | What runs |
| --- | --- | --- | --- |
| core | `lane-core` | The cargo examples and binaries in `scripts/e2e/robot/battery/common/core-tools.txt` | Release crates (`sequent-core`, `velvet`) without services |
| plurality | none (`plurality.robot`) | The isolated stack | The original plurality election smoke test |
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
   default. CI sets both per job: the build job only warns below 10 GB, and the shards fail below
   3 GB and warn below 15 GB. The stack's object storage is a Compose volume of the run's own
   project, which `--down` and the normal teardown remove.
2. Prefer the core lane and a dry run first: `scripts/e2e/run.sh --suite robot --lanes core`. It
   needs no services.
3. For the browser lane, set `STEP_E2E_COMPOSE_OVERLAY=.devcontainer/docker-compose-robot-portal.yml`.
   The overlay builds the release voting and admin portals and pulls a pinned Playwright image.
   Without it the browser lane is skipped with a message, and strict coverage then counts the
   browser cases as outside the run.
4. Read `results/coverage/coverage.md` and the per-lane `log.html` under the results directory
   that `run.sh` prints at the start.

Before each stack lane, `run.sh` also stops with the names of any service that is unhealthy,
restarting or exited with an error, rather than letting the cases fail one by one.

## Run it

```bash
# Everything, with the browser lane (all browser cases)
STEP_E2E_COMPOSE_OVERLAY=.devcontainer/docker-compose-robot-portal.yml \
  scripts/e2e/run.sh --suite robot --nightly

# Core lane only: builds just the cargo examples
scripts/e2e/run.sh --suite robot --lanes core

# Browser lane, every combination
STEP_E2E_COMPOSE_OVERLAY=.devcontainer/docker-compose-robot-portal.yml \
  scripts/e2e/run.sh --suite robot --lanes browser --nightly

# Check every suite with Robot's dry run, without building anything
scripts/e2e/run.sh --suite robot --dry-run-only
```

Without `--nightly` the browser lane runs only the cases tagged `pr`. `--paths event,tally` limits the
core, stack and browser lanes to those battery directories. `--build-only` builds the images and
binaries and stops. `--include TAG`, `--exclude TAG` and `--test NAME` narrow every lane.
Several `--include` options select the union. `--test` and `--include` together select their
intersection. `--keep` leaves the stack running. Remove it later
with `STEP_E2E_PROJECT=<name> scripts/e2e/run.sh --down`.

`run.sh` and `build.sh` need Bash 3.2 or newer, so the Bash that ships with macOS works. CI rejects
Bash 4 syntax in either script with `scripts/e2e/robot/battery/coverage/check_harness.py`. The
scripts also need Docker with Compose v2, Python 3 with pip, and git.

Images and staged binaries are tagged with the HEAD commit. With uncommitted changes the tag also
carries a digest of them (`<commit>-dirty-<digest>`), so two worktrees with different edits never
share an image.

## Replay one case

Run one case by its full name. In the core lane:

```bash
python3 -m pip install --target "$SCRATCH/robot" --require-hashes -r scripts/e2e/robot/requirements.txt
STEP_E2E_BIN_DIR=<directory with battery_rules, battery_audit_ballot and velvet> \
PYTHONPATH="$SCRATCH/robot" python3 -m robot --pythonpath . \
  --test "F01 Velvet counts plurality, areas side by side, weight 1, PAPER count still pending" \
  --outputdir "$SCRATCH/out" scripts/e2e/robot/battery
```

On the stack:

```bash
scripts/e2e/run.sh --suite robot --lanes stack \
  --test "A1 One ballot, online, no grace: only Alice is kept and the late ballot finds voting closed"
```

## Deterministic configuration tables

Configurations are never drawn at random during a run.

- **Plan.** `scripts/e2e/robot/planning/plan_configurations.py` derives the planned rows from
  `configuration-model.json`. The same model always gives the same rows and stable case IDs.

  ```bash
  python3 scripts/e2e/robot/planning/plan_configurations.py --branch release/10.1 --format summary
  python3 scripts/e2e/robot/planning/plan_configurations.py --branch release/10.1 --battery revotes --format stories
  python3 scripts/e2e/robot/planning/plan_configurations.py --branch release/10.1 --format stories \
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
  PYTHONPATH="$SCRATCH/robot" python3 -m robot --pythonpath . --variable BACKGROUND_SEED:4711 \
    --outputdir "$SCRATCH/out" scripts/e2e/robot/battery/ballot/ballot-backgrounds.robot
  ```

## Continuous integration

The workflow `.github/workflows/robot-election.yml` runs on pull requests to `release/10.1`. **The pull
request run is the complete run.** It runs the core, plurality, stack and every browser case. Strict
coverage then requires a passing verdict for every in-scope case.

The work is too long for one hosted job, so the workflow splits it:

| Job | What it does |
| --- | --- |
| `checks` | Unit tests, the plan tests, a Robot dry run and `check_harness.py` |
| `build` | Builds the release binaries and examples once, uploads them for the shards and saves the cargo cache |
| `battery` | Six shards on separate runners, each with its own stack and the build job's binaries: `core-plurality`, `stack-event`, `stack-election-access-ballot`, `stack-tally`, `browser-admin-event` and `browser-portal` |
| `coverage` | Strict coverage over every shard's `output.xml`; runs even when a shard failed |

Each shard gives its lane a budget (`STEP_E2E_LANE_MINUTES`). When the budget runs out, `run.sh` sends
SIGINT to Robot inside its container. Robot stops and still writes its output: the interrupted case and
every case it never reached are FAIL with "Execution terminated by signal", and strict coverage
reports them. A container still running 15 minutes later is killed.

The build job uploads the binaries as the artifact `robot-election-10-1-binaries`, and every shard
downloads it and runs with `--skip-build`. The cargo cache only speeds up later build jobs: GitHub keeps
at most 10 GB of caches per repository and evicts the least recently used. A failed or evicted save
makes the next build job cold, but never a shard. A shard missing a binary stops with
`Missing <bin dir>/<binary>`.

The times below are estimates from the steps each case runs, not measurements. Every shard job adds
the image builds and stack start (about 20 to 40 minutes) to the time after the stack is up.

| Job or shard | Cases | Estimated time |
| --- | --- | --- |
| `build`, cold cache | none | 2 to 4 hours; warm cache 10 to 20 minutes |
| `core-plurality` | about 410 core cases and the plurality smoke test | 15 to 30 minutes |
| `stack-event` | 242 stack cases, mostly import and read-back | 60 to 120 minutes |
| `stack-election-access-ballot` | 60 stack cases with key ceremonies, casts and tallies | 90 to 180 minutes |
| `stack-tally` | 37 stack cases with ceremonies, sheets and tallies | 60 to 150 minutes |
| `browser-admin-event` | 40 cases: 31 admin forms, 9 event branding | 50 to 90 minutes |
| `browser-portal` | 34 voter portal cases: the family, its companions and the ballot layout | 60 to 100 minutes |

Shard jobs time out after 300 minutes and lanes stop after 200.

A green result from an older revision, or from a smoke test such as the plurality election alone,
says nothing about this revision's battery. Only this revision's workflow run, with its `coverage`
job passing, shows that every in-scope case passed.

`workflow_dispatch` takes `browser_set` (`all` or `pr`). GitHub offers it only once the workflow file
exists on the default branch:

```bash
gh workflow run robot-election.yml --ref <branch> -f browser_set=all
```

The nightly `schedule` also fires only from the default branch's copy of the workflow. While the
workflow exists only on `release/10.1`, no nightly run happens.

## Artifacts

Each shard uploads `robot-election-10-1-<shard>` after scanning it for secrets. The `coverage` job
uploads `robot-election-10-1-coverage`. A shard's artifact holds:

| Path | Content |
| --- | --- |
| `robot/core/`, `robot/plurality/`, `robot/stack/`, `robot/browser/` | `output.xml`, `log.html` and `report.html` of each lane |
| `robot/combined/` | All lanes merged with `rebot` |
| `robot/browser/browser/*.png` | One screenshot per passing browser case |
| `robot/browser/browser/demo-PC-08/NN-*.png` | The demo story: one synthetic voter goes from the election list through the voting screen, review and the unfilled-positions dialog to the receipt |
| `coverage/coverage.md`, `coverage/coverage.json` | The shard's own report, without failing (in the coverage artifact: the strict report over all shards) |
| `services.txt`, `bootstrap.json`, `down.log` | Service states, bootstrap timings and teardown log |

The secret scan is `scripts/e2e/robot/battery/coverage/scan_artifacts.py`. It fails the upload if any
file holds:

- a configured password or secret, a JSON web token, a bearer header, a token response or a Keycloak
  session cookie;
- a downloaded auditable ballot, matched by file name or content, or a ballot `randomness` value.

Logs use the default Robot log level. Command-line sessions and voter fixtures live in temporary
directories outside the output.

## Reading the coverage report

`scripts/e2e/robot/battery/coverage/coverage.py` reads the field index at run time. It keeps the rows
whose source marks `[10.1]`. The denominator is pinned at **224 rows in 34 scopes, with 96 finite
domains and 225 release levels**. If the index changes, the check fails in every mode until the pins
are reviewed. Evidence entries never form a denominator.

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
| unreachable | Only a rationale with a `file:line` exists; never counted as verified |
| known defect | A failing case tagged `known-defect`: an ordinary functional defect, reported apart from coverage |
| failed, skipped, not run in scope | The case belongs to this run's lanes but did not pass |
| outside run scope | The case belongs to a lane or browser set this run did not include |
| missing case, no entry | The evidence names no existing case, or the row has no evidence |

The report states the run scope: the lanes that ran and the browser set. With `--strict` the check fails
in any of these cases:

- no lane output was given;
- a lane output is unreadable, for example cut off when its run died (the problem names the lane);
- a lane output holds no executed test;
- a required lane has no output;
- an in-scope case, row, level or family member did not pass, including a required case that
  never ran;
- an evidence or family file is malformed.

Local runs report without failing. Set `STEP_E2E_COVERAGE=strict` to get the CI behaviour.

## Who validated what

Record each validation with where it ran and who ran it. Keep these apart: a GitHub CI run, an agent
running locally in a task checkout, Codex on a developer's laptop, and a person running it themselves.

| Date | Commit | What ran | Where | Who | Result |
| --- | --- | --- | --- | --- | --- |
| | | | GitHub CI / task checkout / laptop | CI / agent / Codex / person | |
