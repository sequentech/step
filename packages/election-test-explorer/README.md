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
  `output.xml`, including the browser lane's, which Robot Framework still runs.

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
node packages/election-test-explorer/index.mjs serve OUTPUT_DIR/robot
```

Open the **private** port 4178 from Codespaces' Ports tab, or
<http://127.0.0.1:4178> locally. The page follows the run: tests appear as they
finish, and a lane that is still running is marked **Running**. Selecting a test adds
`#case=…` to the URL, so the same view can reopen it. Stop the viewer with Ctrl+C.

## Finding tests

- **Search** matches test names, suites, tags and files. As you type, it suggests tags,
  suites and source files (arrow keys to choose, Enter to take one, Escape to close).
  `tag:lane-stack`, `suite:Tally` and `file:access/` narrow the list; every term has
  to match, so `tag:family:access tag:lane-stack revote` is an AND of three.
- **Tags** (in the sidebar) lists every tag of the loaded lanes with its test count,
  grouped by family (`family:`, `lane-`, `layer:`, `scope:`, `field:`, `product:`,
  `value:`, other prefixes, then plain tags). Filter the list; click a tag to add or
  remove it from the search. A tag on a test does the same.
- Filter by lane (the lane cards) and by status.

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
`--embeds DIR`, never from the artifact. `actions RUN_ID --out NEW_REPORT_DIR` saves
the same report, with its downloads, instead of serving it. Alternatively download the
artifact, extract it and open `index.html`: it needs no server or internet connection.
In a saved report, **Incomplete** means a lane had not finished when it was exported.

To reproduce an export locally, supply a new destination and scan it before sharing:

```sh
node packages/election-test-explorer/index.mjs export OUTPUT_DIR/robot NEW_REPORT_DIR
python3 scripts/e2e/robot/battery/coverage/scan_artifacts.py NEW_REPORT_DIR
node --test packages/election-test-explorer/*.test.mjs
```

## Actual Voting Portal capture

PC-08 is a browser-lane case. After the real portal displays the verified
two-selection instructions and the unmarked Alice, Bob and Carol ballot, PC-08
captures only the ballot body. `step-record-pc08` turns that passing capture into a
`run.json` the Explorer shows with the image; CI uploads it as
`election-test-explorer-ballot-<branch>` (`-ovcs` or `-10.1`). To reproduce on a
disposable Linux stack, run PC-08 with the branch's battery runner, then import it:

```sh
scripts/e2e/run-battery.sh --lanes browser --paths portal/cast-dialogs.robot --test 'PC-08*'   # ovcs
STEP_E2E_COMPOSE_OVERLAY=.devcontainer/docker-compose-robot-portal.yml \
  scripts/e2e/run.sh --lanes browser --paths portal/cast-dialogs.robot --test 'PC-08*'   # release/10.1
cargo run --locked --manifest-path packages/Cargo.toml -p e2e --example step-record-pc08 -- \
  "$STEP_E2E_OUTPUT_DIR/robot/browser" "$STEP_E2E_OUTPUT_DIR/pc08" "$(git rev-parse HEAD)"
node packages/election-test-explorer/index.mjs serve "$STEP_E2E_OUTPUT_DIR/pc08"
```

The importer refuses old full-page captures, unrelated tests and screenshots not
backed by a passing PC-08 capture step.

## Data format

Version 2 `explorer.json`: `schemaVersion`, `name`, `generator`, `generated`, `status`
(`passed`, `failed`, `skipped`), `durationMs`, `metadata`, `errors` and `tests`. Each
test has `id` (the suite's long name and the test name), `suite`, `name`, `source`,
`line`, `doc`, `tags`, `status` (also `not-run`), `message`, `start`, `durationMs`
and `steps`; each step has `title`, `kind` (`SETUP`, `TEARDOWN`, `FOR`, `IF`, …),
`args`, `status`, `message`, `durationMs` and nested `steps`. Tests with evidence also
get `files` (`label`, `kind`, `href`, `bytes`, `mediaType`), `views` (`kind`, `label`,
`href`, `bytes`, and in a saved report `data`) and `evidence` (`id`, `reason`,
`problems`). The reader accepts only
these fields, refuses linked files, duplicate test IDs and paths outside the
repository, and reads at most four directory levels below the folder it is given.
