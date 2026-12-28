<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Sequent Election Test Explorer

Every election test is a natural-language `.robot` story: Given an election, When voters
act, Then the stored results say what an election officer expects. The Explorer shows
those stories as they ran — every lane of the
[configuration battery](../../docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-battery-run.md)
and the five-ballot council election — with each test's Given/When/Then steps, the
arguments as written, nested keyword calls, timings, tags, source file and line, and
failure messages. Failed tests show the steps that led to the failure, the exact error,
expected and actual values, and what such a message usually means. Tests with captured
evidence offer their exports and logs as downloads and show their event, ballot and tally
as the portals render them. It runs no commands and serves only the evidence files each
test's manifest lists.

The data comes from [step-robot](../step-robot), the Rust runner of the `.robot`
suites:

- `step-robot --explorer DIR …` writes `DIR/explorer.jsonl` while it runs, one line
  per finished test, then `DIR/explorer.json` when it ends.
- `step-robot --explorer-from output.xml --explorer DIR` converts any Robot
  `output.xml`.

Only the story is kept: log messages and variable values never reach the Explorer.
A failed suite teardown marks the tests below it, as Robot's own result readers do.

## A local or Codespace run

Use Node 20+ and the [Linux test stack prerequisites](../../docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-battery-run.md).
From the repository root, start a lane with the branch's battery runner (each lane
writes `robot/<lane>/explorer/`):

```sh
scripts/e2e/run-battery.sh --lanes core,stack --paths tally   # ovcs
scripts/e2e/run.sh --lanes core,stack --paths tally           # release/10.1
```

In a second terminal, with the output directory the runner printed:

```sh
node packages/election-test-explorer/index.mjs serve OUTPUT_DIR
```

Open the **private** port 4178 from Codespaces' Ports tab, or
<http://127.0.0.1:4178> locally. The page follows the run: tests appear as they
finish, and a lane that is still running is marked **Running**. Selecting a test adds
`#case=…` to the URL, so the same view can reopen it. Stop the viewer with Ctrl+C.
Serving `OUTPUT_DIR` rather than `OUTPUT_DIR/robot` adds the run's coverage, benchmarks
and generated elections (see [The run's other outputs](#the-runs-other-outputs)).

## Finding tests

- **Search** matches test names, suites, tags and files. As you type, it suggests tags,
  suites and source files (arrow keys to choose, Enter to take one, Escape to close).
  `tag:lane-stack`, `suite:Tally` and `file:access/` narrow the list; every term has
  to match, so `tag:family:access tag:lane-stack revote` is an AND of three.
  `field:contest.presentation.blank_vote_policy` (or the bare `field:blank_vote_policy`)
  finds the tests that cover a configuration field, and `value:not-allowed` the tests
  that cover a level, from the run's coverage report and from the `scope:`, `field:`
  and `value:` tags.
- **Tags** (in the sidebar) lists every tag of the loaded lanes with its test count,
  grouped by family (`family:`, `lane-`, `layer:`, `scope:`, `field:`, `product:`,
  `value:`, other prefixes, then plain tags). Filter the list; click a tag to add or
  remove it from the search. A tag on a test does the same.
- Filter by lane (the lane cards) and by status, and order the list by duration to see
  the slowest tests first.

## Running a test again

Every test shows the command that runs it again locally, with a **Copy** button, built
from the metadata step-robot records for its run (`Product`, `Lane`, `Paths`, `Commit`,
`Run id` and `Background seed`):

```sh
scripts/e2e/run-battery.sh --lanes stack --paths tally --test 'NAME' --seed 4711                  # ovcs
scripts/e2e/run.sh --suite robot --lanes stack --paths tally --test 'NAME' --seed 4711           # release/10.1
```

A browser test outside the `pr` set adds `--nightly`, on ovcs a test tagged
`needs-credential-issuer` sets `STEP_E2E_CREDENTIAL_ISSUER=test`, and the plurality lane
keeps its electorate when the run recorded it. The test name is single-quoted for the shell; paths, seeds and
electorates that are not plain values are left out. A failed test has the command in its
failure panel and in the CI job summary. Older runs without the `Product` metadata take
it from the CI shard directory name or the checkout's `scripts/e2e/product`.

## Failures

A failed test shows the path from its Given/When/Then line to the keyword that failed,
the exact error, and *Expected* and *Actual* when the message has a comparison the
Explorer recognises (the battery's `…: expected X, got Y`, Robot's `X != Y`,
`… should be X but was Y`, `The … form shows X for F, not Y`, multi-line diffs). Below
it, **What it usually means** names the kind of failure, what it usually means and
where to look next. The catalog in [interpret.mjs](interpret.mjs) is fixed and was
written from real battery failures (CI runs of both products, the release/10.1
integration runs) and the messages the keyword libraries raise; the first pattern that
matches wins, and nothing outside the catalog is guessed. The CI job summary uses the
same catalog. To add an entry, add a real message to `interpret.test.mjs` first.

Under the error, **Evidence for this failure** links the failed step to the portal view
tab or download it is about (a tally step to the tally, a ballot step to the ballot, a log
step to the electoral log). A test that ran a generated election shows its
`random-election/<seed>.json` (the election, expected and actual results) and the
command that replays it, rebuilt from the record's seed and lane and the run's product
like every other command the page offers (the record's own `replay` text is not shown).

A replay command names the test as a `--test` pattern that matches only that name: `*`,
`?` and `[` are written `[*]`, `[?]` and `[[]`, as Robot's patterns expect. On release/10.1 a replayed browser case runs with the portal
overlay `run.sh` adds itself.

## Evidence, downloads and portal views

When the runner sets `STEP_E2E_EVIDENCE_DIR`, the battery's libraries keep evidence for
failed tests and for one passing test per suite file: `<lane>/evidence/<test id>/` with
an `evidence.json` manifest (the Explorer evidence contract, version 1). The test id is
Robot's (`s1-s2-t3`); the Explorer derives it from the lane's test order and checks the
manifest's test name. The Explorer keeps only the manifest's known fields, bare file
names, files of at most 25 MB (60 MB a test) and view data of the expected shape; it
never follows links, and lists whatever it left out under **Capture problems**. A bad
manifest never stops a report from loading.

- **Downloads**: the election event export, tally export, results report, electoral log,
  event logs and service logs that were captured, with their size. `serve` sends them
  as downloads only; `export` copies them to `downloads/<lane>/<test id>/`.
- **Portal views**: one tab per view. The event and the tally are framed in the admin
  portal's embed (`embeds/admin/embed.html`, protocol `sequent.admin-preview` v1) and
  the ballot in the voting portal's (`embeds/voter/embed.html`, `sequent.voter-preview`
  v2), so they are drawn by the portals' own code from the captured data. A report
  without the embed shows the same data as tables (elections, contests, candidates and
  areas; per contest and area, the votes and the winners) and says that the live
  portal view is not included.

Embeds are built separately (self-contained HTML); add them to a report with
`--embeds DIR`, where `DIR` holds `voter/embed.html` and/or `admin/embed.html`:

```sh
node packages/election-test-explorer/index.mjs serve OUTPUT_DIR/robot --embeds EMBEDS_DIR
node packages/election-test-explorer/index.mjs export OUTPUT_DIR/robot NEW_REPORT_DIR --embeds EMBEDS_DIR
```

`fixtures/embeds/` holds stand-ins that answer both protocols, for the tests.

The five-ballot election alone: `scripts/e2e/run.sh --suite robot` on ovcs,
`scripts/e2e/run.sh --lanes plurality` on release/10.1, then serve `OUTPUT_DIR/robot`.

## GitHub Actions

The `coverage` job of `.github/workflows/robot-election.yml` builds one Explorer for
every shard of the run and uploads it as `election-test-explorer-battery-<branch>`
(`-ovcs` or `-10.1`); the run page lists every lane's totals and each failed test
with the step that failed. To open it without handling a ZIP, from this checkout:

```sh
node packages/election-test-explorer/index.mjs actions RUN_ID
```

Use the numeric run ID from the GitHub Actions URL, with GitHub CLI signed in for
Actions read access to sequentech/step and `unzip` installed. The command verifies the
downloaded archive digests, reads only the embedded data and known files, deletes its
temporary files and renders the data with **local** code; the evidence files of the
artifact are served from memory, and portal embeds only come from a local
`--embeds DIR`, never from the artifact. The notes the report was saved with stay
above the views, each named by its artifact. Only the run's own families are shown: an
artifact saved without them shows none, never this checkout's in their place. `actions
RUN_ID --out NEW_REPORT_DIR` saves the same report, with its downloads, instead of
serving it. Alternatively download the
artifact, extract it and open `index.html`: it needs no server or internet connection.
In a saved report, **Incomplete** means a lane had not finished when it was exported.

To reproduce an export locally, supply a new destination and scan it before sharing:

```sh
node packages/election-test-explorer/index.mjs export OUTPUT_DIR/robot NEW_REPORT_DIR
packages/rust-local-target/debug/step-robot scan-artifacts NEW_REPORT_DIR
STEP_E2E_STEP_ROBOT=$PWD/packages/rust-local-target/debug/step-robot node --test packages/election-test-explorer/*.test.mjs
```

The replay and pattern tests run a built step-robot (`STEP_E2E_STEP_ROBOT`, else this
checkout's `packages/rust-local-target/debug/step-robot`). Without one they skip; with
`STEP_E2E_REQUIRE_TOOLS=1`, which the robot-election workflow sets in the steps after its build,
they fail, so a skip there cannot hide that they never ran.

## The run's other outputs

Given the whole output directory (or a directory of CI shards), the Explorer also reads
these files when they are there, each with its own whitelisted reader. A file that
does not read is left out and named above the views (**report files were left out**);
it never stops the report.

| View | File | What it shows |
| --- | --- | --- |
| Coverage | `coverage/row-states.json` | Every reviewed configuration row with its state, and each level with its state, credit kinds and the cases that cover it; a case opens its test |
| Enum variants | `coverage/enum-variants.json` | Per enum and each row that maps to it, which variants are covered at runtime, only through the admin portal, only in storage, refused, unreachable or missing; the view is left out without the file |
| Families | `scripts/e2e/robot/battery/*/family.json` | Each family's rows as a grid of its factors, the matched controls (the cell where a row differs from its partner) and the four corners, with each row's case and status |
| Benchmarks | `benchmarks/run.json` (or an older run's `tally-benchmark/run.json`) | Each metric's value, allowance and verdict (within, slower, worse, no baseline, report only, unjudged, missing), the tolerance a drifting runner widened, why a value is missing, and a sparkline of the recorded runs with this one; each case's waits for the idle stack before its calibrations (the stack's cores against the idle bound, the busiest containers of a stack that did not go idle, and the containers no CPU sample said anything of) and the drift of each rate, and the busy calibrations a pull request's run only warned on; **No history: nothing judged** when the run read no recorded runs |
| Slowest | the lanes | Per lane, the slowest tests and story steps |
| History | `--history FILE` | Each test's pass rate and durations over the recorded full runs, and the tests that passed and failed on one commit, in two runs or two attempts of one run (flaky) |
| On a test | `random-election/<seed>.json` | The generated election the test ran |

The families come from this checkout's battery, or from the `families/` folder of a
saved report (an Actions run's report shows only its own). With several shards, `--coverage DIR` names the combined coverage report
(`DIR/row-states.json`); without it the Explorer uses the only one it finds. Each view
has its own URL (`#view=coverage`).

### History of full runs

```sh
node packages/election-test-explorer/index.mjs history OUTPUT_DIR HISTORY_FILE [--run-id ID --attempt N --commit SHA --date ISO --keep 30]
node packages/election-test-explorer/index.mjs export OUTPUT_DIR NEW_REPORT_DIR --history HISTORY_FILE
```

`history` adds the run's results to `HISTORY_FILE` (version 1: the test ids once, then
per run its id, attempt, commit, date and `[test, p|f|s|n, ms]` for each test) and keeps
the newest `--keep` runs, ordered by when they ran. Each attempt of a run (`--attempt`,
default 1; a run recorded without one is attempt 1) is kept beside the others, so a test
that failed and then passed on a re-run shows as flaky; only the same attempt recorded
again replaces its entry. The run id and commit default to the lanes' `Run id` and
`Commit` metadata. A file that cannot be read (damaged, or written by a newer Explorer)
is left as it is: the command fails and adds nothing, rather than replace every
recorded run with this one. In CI the coverage job restores the newest file from the
Actions cache on every run and adds each full run's attempt to it (`--attempt` from
`github.run_attempt`, the commit a pull request's head). A full scheduled or dispatched
run of the base branch saves it under a key of its run and attempt (GitHub fires
schedules only on the default branch, so on these branches a dispatch with every browser
case); pull requests never save it. When the run cannot be added, the job says so in its
summary and does not save.

Runs recorded before test ids took the `<source file>::<test name>` form keep their
older ids, which no newer run shares: those entries leave the history as newer runs
replace them, and `diff` against such a run lists its tests as new and removed.

### Comparing two runs

```sh
node packages/election-test-explorer/index.mjs diff A B --out NEW_DIFF_DIR
```

`A` and `B` are results directories or Actions run ids. It prints, and writes as a
static page, the status changes, the new and removed tests, and the tests whose duration
changed by more than 20% (when either time is at least one second; a test that ran in
0 ms or untimed before is slower when it now takes a second or more). A test only one
run has is new or removed only when the other run ran its part of the battery: its lane,
over paths that hold its suite, and for a browser case outside the `pr` set, such cases.
Otherwise it is listed as **not run** in that run (a CI shard, a `--paths` run, the `pr`
browser set), not as removed. For an older run, which records neither its lane nor its
paths, the suite files its tests came from stand for its paths. A lane split into CI shards
counts as whole only when the report holds every shard the run's plan gave that lane: the
shards of a full CI run record their name (`Shard`) and the plan (`Plan`, `shard=lanes ...`),
so a suite or directory the other run never listed is new or removed. When a planned shard's
report is missing, the lane is only the paths its other shards list. A shard whose run holds only
part of what it was to run is not present either, and its paths say nothing: a lane still live
(`explorer.jsonl`), or one a signal stopped (`"interrupted": true` in its `explorer.json`, which
step-robot writes when the lane's watchdog, past its budget, or Ctrl-C stopped it), so the cases
it never reached are not run, not removed. The plurality lane, which always runs whole, is no
exception: the benchmark cases a stopped (or hard-killed) plurality run never reached are not run.

## Actual Voting Portal capture

PC-08 is a browser-lane case. After the real portal displays the verified
two-selection instructions and the unmarked Alice, Bob and Carol ballot, PC-08
captures only the ballot body. `step-record-pc08` turns that passing capture into a
`run.json` the Explorer shows with the image; CI uploads it as
`election-test-explorer-ballot-<branch>` (`-ovcs` or `-10.1`). To reproduce on a
disposable Linux stack, run PC-08 with the branch's battery runner, then import it:

```sh
scripts/e2e/run-battery.sh --lanes browser --paths portal/cast-dialogs.robot --test 'PC-08*'   # ovcs
scripts/e2e/run.sh --suite robot --lanes browser --paths portal/cast-dialogs.robot --test 'PC-08*'   # release/10.1
cargo run --locked --manifest-path packages/Cargo.toml -p e2e --example step-record-pc08 -- \
  "$STEP_E2E_OUTPUT_DIR/robot/browser" "$STEP_E2E_OUTPUT_DIR/pc08" "$(git rev-parse HEAD)"
node packages/election-test-explorer/index.mjs serve "$STEP_E2E_OUTPUT_DIR/pc08"
```

The importer refuses old full-page captures, unrelated tests and screenshots not
backed by a passing PC-08 capture step.

## Data format

Version 2 `explorer.json`: `schemaVersion`, `name`, `generator`, `generated`, `status`
(`passed`, `failed`, `skipped`), `durationMs`, `metadata`, `errors` and `tests`. Each
test has `id` (`<source file>::<test name>`, the same whatever `--paths` the shard ran,
so runs, shards and the history match a test by it; the Explorer uses it only as a key and
in the `#case=` link, never as a path; evidence folders use Robot's own id), `suite`, `name`, `source`,
`line`, `doc`, `tags`, `status` (also `not-run`), `message`, `start`, `durationMs`
and `steps`; each step has `title`, `kind` (`SETUP`, `TEARDOWN`, `FOR`, `IF`, …),
`args`, `status`, `message`, `durationMs` and nested `steps`. Tests with evidence also
get `files` (`label`, `kind`, `href`, `bytes`, `mediaType`), `views` (`kind`, `label`,
`href`, `bytes`, and in a saved report `data`) and `evidence` (`id`, `reason`,
`problems`). The reader accepts only
these fields, refuses linked files, duplicate test IDs and paths outside the
repository, and reads at most four directory levels below the folder it is given.

A saved report embeds, beside `runs` and `tests`, `coverage` (`rowStates`,
`enumVariants`), `benchmarks` (each with its `shard`), `families` (each with its `key`),
`history` (`runs`, each `{runId, attempt, commit, date}`, and per test id
`[run index, status, ms]`), `problems`, and per test
`randomElections`; each is in the shape its reader in [readers.mjs](readers.mjs) and
[history.mjs](history.mjs) returns, so `actions RUN_ID` reads it back with the same
readers.
