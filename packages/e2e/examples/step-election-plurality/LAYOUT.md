<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Native Voting Portal layout pilot

```sh
scripts/e2e/run.sh --suite rust-ballot-layout
# Or run one original story:
scripts/e2e/run.sh --suite rust-ballot-layout --layout-case P6c
```

This opt-in local pack preserves 22 exact Robot IDs and case titles from
`ballot-layout.robot`. Each imports and opens a fresh synthetic product
election, observes its named behavior through the browser at the right
stage, then challenges Alice alone. The release Rust verifier checks Alice's
stored candidate identity and that the challenge never became a cast vote.
No auth data, opening, browser trace, or screenshot is exported.

| Cases | Observation |
| --- | --- |
| P3, P4, P5 pairs | Visible start title, declaration controls, and exact Back destination |
| P6a–c and P7a/b | List visibility and ARIA toggle state, or the list's separate checkbox |
| P9a–c | English, French, and plain-text fallback from the correct screen |
| P10a/b | Exact ordered list headings and the subtype heading |
| P12a/b, P13a/b, P14a/b | Plain/missing contest descriptions, all three icon shapes, and computed columns |

The P12–P14 fixtures recreate each named Robot election independently. They
do not replace coverage of dispatching within Robot's shared contest-looks
event. The broader 26 legacy layout cases are still Robot-only: P1a/b,
P2a/b, P11a/b, P15a/b, P16a/b, P17a/b, P18a/b, P19a/b, P20a–c,
P21a/b, P22a/b, S1a/b and S2. None of the ported cases has been accepted as
an authoritative replacement.

The probes also run against a deliberately small synthetic DOM in the pinned
private Chromium container. Those tests check that the probes distinguish
both sides of each pair and reject the swapped result; they are not a
release-stack integration result. The release-stack run and same-revision
comparison remain required. Robot still owns the coverage gate, and CI does
not start this local pack.
