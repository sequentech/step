<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Native ballot-screen rules

These 13 synthetic cases replay every row stopped by the voting screen from
[ballot-meaning.robot](../../../scripts/e2e/robot/battery/ballot/ballot-meaning.robot):

Representative cases:

| Native case ID | Original story | Expected result |
| --- | --- | --- |
| ballot-meaning-row-14-bo | Row 14: Bo marks Mayor invalid and votes Y for Council | Per-contest voting screen requires a change |
| ballot-meaning-row-19-ed | Row 19: Ed leaves both contests empty | Packed voting screen requires a change |

The example reuses the Town Hall fixture and the OVCS
battery_audit_ballot helper. Each case generates a disposable key, builds
the ballot style, checks all five policy settings and the published key, then
runs the OVCS screen rules. These stories stop at the screen: this
port does not cast, open, or audit a ballot, launch a browser, or run a service.
The existing Robot cases and strict coverage gate remain unchanged.

From the repository root, run:

    cd packages
    cargo build --locked -p sequent-core --features default_features,areas --example battery_audit_ballot
    report="$(mktemp -d)/screen"
    cargo run --locked -p e2e --example step-ballot-screen -- \
      "$(pwd)/target/debug/examples/battery_audit_ballot" "$report"
    node election-test-explorer/index.mjs serve "$report"

Append a native case ID to the runner invocation to run only that case. The
report has one Explorer manifest per case, with statuses and original test
names. It does not contain any generated keys, ballot selections, or helper
responses.

## Council review decisions

The same command also runs 32 synthetic Council review combinations and
two publication refusals. Append `core-review-r25` to inspect one case:
Alice is the only selection, Next must not warn, and the OVCS checker
must report an unfilled seat for review. These are **core decisions**, not
proof of the rendered portal dialog. See [the review cases](election_rules/review.json).

## Election rules

The companion example runs 253 service-free cases using the OVCS
`battery_rules` helper. From `packages/`:

    cargo build --locked -p sequent-core --features default_features,areas --example battery_rules
    report="$(mktemp -d)/election"
    cargo run --locked -p e2e --example step-contest-marks -- \
      "$(pwd)/target/debug/examples/battery_rules" "$report"
    node election-test-explorer/index.mjs serve "$report"

The [rule files](election_rules/) pair synthetic inputs with literal expected
outputs. Paths are JSON pointers; `<absent>` means omit the property, not
set it to null. Marks, ranks and points are one-based. The five election
suites start with permissive contest policies and bounds 0–2. The 43 event
and candidate refusals start with the original Council policy defaults.
They check why the ballot builder refused a setting, not whether import
or another service refused it.

## Fixed-voter area counts

The 29 Velvet cases start after decode. The same nine synthetic voters
cast in North and South, with optional approved sheets. The per-candidate
expected counts in [counts.json](election_rules/counts.json) follow Alice,
Bob and Carol in that order. An empty array means Velvet must report no
candidate rows, not three zeroes. No tally is computed by the test runner.
This checks the OVCS count, **not** approval filtering in Windmill.

    cargo build --locked -p velvet --bin velvet
    report="$(mktemp -d)/area-count"
    cargo run --locked -p e2e --example step-area-count -- \
      "$(pwd)/target/debug/velvet" "$report"
    node election-test-explorer/index.mjs serve "$report"

## Accepted Town Hall ballots and packed codec

The same runner also handles the 115 accepted cases in the Town Hall table,
four comparisons of the OVCS packed encoder, and six display backgrounds
(reference, all changed and four seeded selections). PRs keep seed 1.
For a replay, set `STEP_ROBOT_BACKGROUND_SEED` identically on the screen
runner and coverage checker. The report directory contains the seed and
replay command in `background-seed.json`. Each display
background checks all five voters against the original base expectations.

The [fixture](election_rules/meaning.json) keeps the five settings followed
by the portal whole-blank flag. Each check lists the voter, screen outcome,
Mayor, Council and whole-ballot mark. The synthetic challenge must pass both
opening verification and trustee decryption, with the expected selections,
errors, alerts and marks. Keys and challenge files never enter the report.

    # From packages/, after building the helper above
    cargo run --locked -p e2e --example step-ballot-screen -- \
      "$(pwd)/target/debug/examples/battery_audit_ballot" \
      "$(mktemp -d)/report" ballot-meaning-row-01-ada
