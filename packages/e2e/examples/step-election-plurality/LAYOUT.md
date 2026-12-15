<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Native Voting Portal layout pilot

```sh
scripts/e2e/run.sh --suite rust-ballot-layout
# Or run one original story:
scripts/e2e/run.sh --suite rust-ballot-layout --layout-case P6c
```

This opt-in local pack preserves 50 exact Robot IDs and case titles from
`ballot-layout.robot`. Each imports and opens a fresh synthetic product
election, observes its named behavior through the browser at the right
stage, then challenges Alice, Bob, or Alice and Dan as named in the corresponding
scenario. The release Rust verifier checks the exact stored candidate identity
and that the challenge never became a cast vote.
No auth data, opening, browser trace, or screenshot is exported.

| Cases | Observation |
| --- | --- |
| P1a/b and P20a–c | Real Next transitions across one or two contest pages; precise Review content and order |
| P2a/b | Explicit invalid candidate is in exactly the configured top/bottom container |
| P11a/b | Two eligible/open elections, reversed order, and City council opened by label |
| P3, P4, P5 pairs | Visible start title, declaration controls, and exact Back destination |
| P6a–c and P7a/b | List visibility and ARIA toggle state, or the list's separate checkbox |
| P9a–c | English, French, and plain-text fallback from the correct screen |
| P10a/b | Exact ordered list headings and the subtype heading |
| P12a/b, P13a/b, P14a/b | Plain/missing contest descriptions, all three candidates' icon shapes, and computed columns |
| P15a/b, P22a/b | Configured subtype order and key fallback when using legacy heading fields |
| P16a/b, P21a/b | Eight real visits with exact complete sets and stable or changing order |
| P17a/b | English-reader experience with French or English election defaults |
| K1a/b | Open and closed kiosk entries, channel and receipt match, empty withheld election |
| P18a/b | Matching pair of north candidates with or without the exact per-type error |
| P19a/b | Radio replaces a mark; cumulative keeps two until the voter removes Alice |
| S1a/b and S2 | Mobile slate expansion/visibility, stable IDs, localization fallback, and clicking the mapped slate |

The named shared-event cases recreate the referenced Robot election
independently. They do not replace coverage of dispatching among elections in
the original shared contest-looks or orders-and-languages events. Kiosk uses the two channel variants together without the three other slate elections. No
ported case has been accepted as an authoritative replacement.

The probes also run against a deliberately small synthetic DOM in the pinned
private Chromium container. Those tests check that the probes distinguish
both sides of each pair and reject the swapped result; they are not a
release-stack integration result. The release-stack run and same-revision
comparison remain required. Robot still owns the coverage gate, and CI does
not start this local pack.
