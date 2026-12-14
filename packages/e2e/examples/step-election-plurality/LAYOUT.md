<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Native P3–P5 Voting Portal layout pilot

```sh
scripts/e2e/run.sh --suite rust-ballot-layout
# Or run one original story:
scripts/e2e/run.sh --suite rust-ballot-layout --layout-case P5b
```

This opt-in local pack preserves the six Robot IDs and case titles from
`ballot-layout.robot`: P3a/P3b title source, P4a/P4b declaration, and P5a/P5b
Back destination. Each case imports and opens one fresh synthetic, product
election and observes only its matching browser behavior. It then returns to
the ballot as needed, challenges Alice alone, verifies the actual stored
candidate identity with the release Rust verifier and verifies zero cast votes.
No auth data, opening, trace, or screenshot is exported.

The Playwright probes can also be tested in the pinned private browser
container with a deliberately small synthetic DOM. This verifies the probe
distinguishes both sides of each pair and rejects a swapped result; it is not
an Admin/Voting Portal integration result. The full release-stack run and
same-revision comparison have not yet been verified. Neither this pack nor
its results are enrolled in the required coverage gate; Robot remains
authoritative.
