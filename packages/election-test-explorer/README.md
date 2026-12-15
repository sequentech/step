<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Sequent Election Test Explorer

Every election test is a natural-language `.robot` story: Given an election, When voters
act, Then the stored results say what an election officer expects. The Explorer shows
those stories as they ran — every lane of the
[configuration battery](../../docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-battery-run.md)
and the five-ballot council election — with each test's Given/When/Then steps, the
arguments as written, nested keyword calls, timings, tags, source file and line, and
failure messages. It runs no commands and serves no files of the run.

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
`#case=…` to the URL, so the same view can reopen it. Filter by lane, status, or
search a test name, suite, tag or file. Stop the viewer with Ctrl+C.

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
temporary files and renders the data with **local** code. Alternatively download the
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
`args`, `status`, `message`, `durationMs` and nested `steps`. The reader accepts only
these fields, refuses linked files, duplicate test IDs and paths outside the
repository, and reads at most four directory levels below the folder it is given.
