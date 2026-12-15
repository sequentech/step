<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Native P8 Voting Portal branding pilot

On a disposable Docker-capable test host:

```sh
scripts/e2e/run.sh --suite rust-event-branding
# Or run one original story:
scripts/e2e/run.sh --suite rust-event-branding --branding-case branding-event-logo
```

The nine case titles are exactly those in
`scripts/e2e/robot/battery/event/event-branding-in-portal.robot`. Each creates
and publishes its own synthetic event with one voter, opens the release
Voting Portal in a fresh private Chromium context, and checks its actual
branding: logo identity and version visibility, tab title, tab icon, or
computed letter spacing. The voter reviews Alice alone and downloads a
challenge; the release Rust verifier independently opens it for Alice's
stored candidate ID and verifies that no vote was stored. It never casts.

This uses the version-matched local browser overlay, with no host ports.
Two element crops (event logo and Alice's title) are checked and stored only
in per-case scratch, then deleted with it. No auth or challenge image, ballot
opening, receipt ID, credentials, traces, or image downloads are exported.
The Explorer receives only case results and generic milestones. The suite
refuses CI and `--keep`; the ordinary launcher and required Robot matrix do not
invoke it.

The full browser pack has not yet been proven against the release test stack.
Before treating it as parity, run both implementations at the same release
revision, compare all nine observed branding branches and opened-ballot
results, and account for Robot's additional malformed-opening negative
control. Robot remains authoritative.
