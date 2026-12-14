<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Native 10.1 election test pilots

Both stories use the release CLI and product interfaces in a disposable Compose
project. The shared stack bootstrap is still Python. Robot still runs as the
authoritative coverage gate, including these stories; this does not migrate OVCS.

| Rust suite | Existing case | What the native story checks |
| --- | --- | --- |
| rust-plurality | plurality.robot | Import, synthetic electorate, two-trustee ceremony, publish/open, five independent authenticated portal casts and matching receipts, close/tally, persisted turnout, candidate totals (Alice 4, Bob 3, Carol 1), and elected order. |
| rust-revote-contract | battery/access/revote-limit.robot, first two cases | One synthetic voter; persisted limit of two ballots, online enabled and kiosk disabled, no grace, and cast confirmation; automatic ceremony and publication; published limit of two, no grace, and a one-mark contest. |

The revote contract story does not cast a ballot or verify a rejected third
attempt or results. The third revote case stays in Robot. Its native report
contains assertion statuses, not raw imported documents or service responses.
The revote story is available locally and still needs live stack parity; it
does not add a hosted job.

Run from the repository root with Docker available:

    scripts/e2e/run.sh --suite rust-revote-contract

This starts a fresh disposable stack; use a separate output directory from any
prior plurality run. The launcher prints the directory for the run. Pass its
explorer subdirectory to the Explorer to browse the timeline.

### Native PC-08 browser pilot (not a coverage replacement yet)

`step-election-plurality --pc08-browser` uses a disposable Compose stack and the
real Voting Portal. Rust authors the one-voter fixture, verifies the published
settings, proves the challenged ballot opens without being stored, checks the
fresh receipt against the one saved ballot and verifies the tally. The
Playwright helper runs only browser interactions in a fresh Chromium context.
Only the unmarked ballot body can be attached, after the complete case passes.

Before enabling the pilot in CI, install Node at `/usr/local/bin/node` and
`pc08-browser.mjs` at `/opt/step-e2e/browser` with its matching Playwright Node
dependency. The private server at `ws://voting-portal:3333/` must match that
client's major/minor version; the existing Robot server and locked portal Node
client currently differ. Never expose the browser service on a host port.
Retain the Robot PC-08 in CI until both implementations are compared on the
same release and disposable infrastructure. Native currently exports only the
unmarked ballot body, not full-page Robot screenshots.
