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

The example reuses the Town Hall fixture and the release
battery_audit_ballot helper. Each case generates a disposable key, builds
the ballot style, checks all five policy settings and the published key, then
runs the release screen rules. These stories stop at the screen: this
port does not cast, open, or audit a ballot, launch a browser, or run a service.
The existing Robot cases and strict coverage gate remain unchanged.

From the repository root, run:

    cd packages
    cargo build --locked -p sequent-core --features default_features --example battery_audit_ballot
    report="$(mktemp -d)/screen"
    cargo run --locked -p e2e --example step-ballot-screen -- \
      "$(pwd)/target/debug/examples/battery_audit_ballot" "$report"
    node election-test-explorer/index.mjs serve "$report"

Append a native case ID to the runner invocation to run only that case. The
report has one Explorer manifest per case, with statuses and original test
names. It does not contain any generated keys, ballot selections, or helper
responses.
