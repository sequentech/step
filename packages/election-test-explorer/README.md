<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Sequent Election Test Explorer

The OVCS pilot follows **Five ballots elect two council members**.
A native Rust driver runs the same story separately from the existing Robot
coverage gate. The Rust runner records progress and independently checks the stored results. The Explorer shows the steps and, on success, the actual turnout,
candidate totals and winners. It does not run shell commands from the browser.

The [native plan](../../scripts/e2e/native-cases.tsv) lists 465 required cases
for a full native run. Compared with 10.1, OVCS adds ten layout and time-zone
cases, omits seven unsupported slate metadata cases and checks an unknown
signing value instead of rejecting supported credential signing. Its seven
additional challenge controls stay in Robot. These native cases are not the
whole battery. [Run individual rule cases](../e2e/examples/step-ballot-screen.md).

## Codespace or local development

Use the PR branch, Node 20+ and the existing
[Linux test stack prerequisites](../../docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-battery-run.md).
Allow room for Docker builds and the stack's free-space check. From the repo
root, choose a **fresh directory for every run** on the Docker-visible workspace.

Terminal 1:

```sh
mkdir -p .cache
export STEP_E2E_OUTPUT_DIR="$(mktemp -d "$PWD/.cache/council.XXXXXX")"
mkdir "$STEP_E2E_OUTPUT_DIR/explorer"
echo "$STEP_E2E_OUTPUT_DIR/explorer"
scripts/e2e/run.sh --suite rust-plurality
```

Terminal 2, using the path printed above in place of RUN_DIR:

```sh
node packages/election-test-explorer/index.mjs serve RUN_DIR
```

Open the **private** port 4178 from Codespaces' Ports tab, or
<http://127.0.0.1:4178> locally. The launcher prints the forwarded URL in a
Codespace. Selecting a scenario adds
`#case=…` to the URL, so the same private viewer can reopen it directly.
The viewer waits for the first step during
setup and refreshes automatically. It shows a timeline, not a live browser
stream. Stop the viewer with Ctrl+C. If setup fails before the first snapshot,
check the runner rather than treating an empty screen as a passing test.

The shared Compose launcher and bootstrap still use existing Python helpers.
The native lifecycle itself does not invoke Robot or Python.

## GitHub Actions

To open a run **without handling a ZIP**, from this checkout in a Codespace or locally:

```sh
node packages/election-test-explorer/index.mjs actions RUN_ID
```

Use the numeric run ID from the GitHub Actions URL. With GitHub CLI signed in
for Actions read access to sequentech/step and `unzip` installed, open private
port 4178 as above. The local viewer combines the available native scenarios and
PC-08 ballot capture. It verifies the downloaded archive digests, reads only
known files, deletes temporary files and renders the data with **local** code.
GitHub still stores the authenticated ZIP; this does not deploy a public site.
Restart the command to pick up a later artifact.

Alternatively:

Download `election-test-explorer-native-ovcs` (native Rust) or
`election-test-explorer-ballot-ovcs` (PC-08 browser case) from the run, extract the archive
and open `index.html` directly. It needs no server or internet connection.
In a saved report, **Incomplete** means the runner had not recorded a final
status at export. A failed checkpoint does not publish an unverified tally.

To reproduce the export locally, supply a new destination and scan it before sharing:

```sh
node packages/election-test-explorer/index.mjs export RUN_DIR NEW_REPORT_DIR
python3 scripts/e2e/robot/battery/coverage/scan_artifacts.py NEW_REPORT_DIR
node --test packages/election-test-explorer/*.test.mjs
```

The viewer reads version 1 `run.json` from a dedicated case directory or
subdirectories with distinct case IDs. Only approved synthetic fields and the
declared `tally-summary.json` counts are included. Unknown artifact paths,
raw logs, credentials and ballot openings do not belong in these manifests.
No arbitrary file server or public preview is required.

## Actual Voting Portal capture

PC-08 is a separate browser scenario, not a screenshot of the native
five-ballot run. After the real portal displays the verified two-selection
instructions and the unmarked Alice, Bob and Carol ballot, PC-08 captures only
the ballot body. The account header, authentication screens, audit openings
and cast receipts are not part of this Explorer preview.

To reproduce on a disposable Linux stack with the existing portal overlay,
set a fresh `STEP_E2E_OUTPUT_DIR` as above, then run:

```sh
scripts/e2e/run-battery.sh --lanes browser --paths portal/cast-dialogs.robot --test 'PC-08*'
"$PWD/.cache/backend-e2e/bin/step-record-pc08" \
  "$STEP_E2E_OUTPUT_DIR/robot/browser" "$STEP_E2E_OUTPUT_DIR/pc08" "$(git rev-parse HEAD)"
node packages/election-test-explorer/index.mjs serve "$STEP_E2E_OUTPUT_DIR/pc08"
```

The importer refuses old full-page captures, unrelated tests and screenshots
not backed by a passing PC-08 capture step. This is saved evidence, not a live
Voting Portal or Admin Portal session.

## Downloads on a passed native run

- **Election setup (JSON)**, when available, is the portable synthetic election
  configuration, not an Admin Portal export ZIP or a backup. To recreate the configuration in a
  disposable OVCS test environment with a configured Step CLI, run:

  ```sh
  step-cli step import-election --file-path election-setup.json --is-local
  ```

  The native driver imports these exact synthetic bytes as a second event and
  checks the saved contest, candidates, area assignment, channel and revote limit
  before declaring the download. The configuration panel lets you try selecting
  candidates without casting anything. It is not a live Admin Portal session.
  The setup uses the destination's default Keycloak realm. It does not contain the
  roster, ballots, ceremony keys or tally state.
- **Tally report (HTML)**, when available, is the original aggregate report
  produced by the product. Download it and open it on your computer; the
  Explorer does not execute report content in the app.

Keep the extracted `downloads/` folder beside `index.html`. The pilot does not
publish raw tally archives, realm exports, or PDFs. CI scans the standalone
HTML and each original text download before uploading.

## Replay a verified checkpoint locally

Use the live viewer directions above, substituting the command shown under
**Verified checkpoints** in the council case. For example:

```sh
scripts/e2e/run.sh --suite rust-plurality --keep --replay-to open
```

Each replay starts a fresh disposable election. Pick `imported`, `ceremony`,
`open`, `cast` or `tally`. The driver stops after verifying that milestone;
it does not roll back or resume a saved run. The Explorer shows the verified
history, and at `tally` the checked totals. A replay is **skipped** for
coverage, never a full pass. The CLI rejects replays in CI and without
`--keep`. No Admin or voting credentials or service ports are exposed.
Use the cleanup command printed by the launcher to remove the retained stack.
