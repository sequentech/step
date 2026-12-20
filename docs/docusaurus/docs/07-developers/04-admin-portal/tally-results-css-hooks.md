---
id: admin_portal_tally_results_css_hooks
title: Tally Results CSS Hooks
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

The tally results of the Admin Portal carry stable CSS classes, so a tenant's
custom CSS (**Settings > Look & Feel > Custom CSS**) can restyle them without
relying on generated MUI classes, translated labels or row positions.

## Participation Summary

The Participation Summary table, shown for each contest and area of a tally,
gives every row the class `.seq-tally-results-participation-summary__row` and
a modifier for the figure it shows:

| Row                      | Selector                                                                |
| ------------------------ | ----------------------------------------------------------------------- |
| Eligible Voters          | `.seq-tally-results-participation-summary__row--eligible-census`        |
| Total Auditable Votes    | `.seq-tally-results-participation-summary__row--total-auditable-votes`  |
| Total Votes Counted      | `.seq-tally-results-participation-summary__row--total-votes-counted`    |
| Total Valid Votes        | `.seq-tally-results-participation-summary__row--total-valid-votes`      |
| Total Invalid Votes      | `.seq-tally-results-participation-summary__row--total-invalid-votes`    |
| Explicitly Invalid Votes | `.seq-tally-results-participation-summary__row--explicit-invalid-votes` |
| Implicitly Invalid Votes | `.seq-tally-results-participation-summary__row--implicit-invalid-votes` |
| Blank Votes              | `.seq-tally-results-participation-summary__row--blank-votes`            |
| Explicit Blank Votes     | `.seq-tally-results-participation-summary__row--explicit-blank-votes`   |
| Implicit Blank Votes     | `.seq-tally-results-participation-summary__row--implicit-blank-votes`   |
| Weight (weighted votes)  | `.seq-tally-results-participation-summary__row--weight`                 |

Every row but Weight is shown whenever the table is. The Weight row is shown
only in the results of an area, when the election event's weighted voting
policy is areas weighted voting. A contest or area without a participation
summary shows the message `.seq-tally-results-participation-summary__empty`
instead of the table, so none of these rows exist there.

Within a row, the cells are `.seq-tally-results-participation-summary__label-cell`,
`.seq-tally-results-participation-summary__value-cell` and
`.seq-tally-results-participation-summary__percent-cell`. The whole widget is
`.seq-tally-results-participation-summary`, and its table is
`.seq-tally-results-participation-summary__table`.

For example, to highlight the valid votes:

```css
.seq-tally-results-participation-summary__row--total-valid-votes td,
.seq-tally-results-participation-summary__row--total-valid-votes th {
    font-weight: 700;
}
```

The modifiers are the values of `EParticipationSummaryRow` in
`packages/ui-essentials/src/components/TallyResults/types.ts`. Renaming one
breaks the custom CSS of existing tenants, so a unit test pins the list.
