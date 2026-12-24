---
id: election_management_election_publish
title: Publish
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->


To commit any changes to an Election, they must be published using this tab. Additionally, you can start, pause, and stop individual Elections here.

All publications and their respective changes can be viewed in the table using the "eye" icon.

The **Status** column is explained in
[Publish History](../02-election-event/09-election_management_election-event_publish.md#publish-history).

### Toolbar

The buttons above the table are icons. Hover over one to see what it does.

### Table Options

- **Columns**: Enable or disable specific columns for display.
- **Add Filter**: Create text filters for the table by column.

### Actions

- **Start Election**: Begin the Election.
- **Pause**: Temporarily halt the Election.
- **Stop Election**: End the Election.
- **Publish Changes**: Apply any changes to this Election.  

What each status means for ballots, including the grace period: [When Ballots Are Accepted](./07-election_management_election_ballot-acceptance.md).

---

## Publish Changes / Preview

Changing settings in the Admin Portal will not apply them until they have been published. Publishing changes is done by selecting **Publish Changes** in the Publish tab.

Publishing an Election's own changes needs `publish-write` or
`publish-election-write`. `publish-election-write` covers only an Election's own
publication: it doesn't publish the whole Election Event, and doesn't export a
publication.

### Steps to Publish Changes

1. Select **Publish Changes**.
2. Confirm with your second factor, the code from your authenticator app or your passkey (sensitive operations ask for it again).
3. Review the changes.
4. (Optional) Select **Preview** to open the Voting Portal changes in a separate tab (per Area).
5. Select **Publish Changes** again to apply the changes.

### Publish Later

You can leave the review screen while the ballots are generated, and publish
the result later from the table. See
[Publish Later](../02-election-event/09-election_management_election-event_publish.md#publish-later).

### Additional Actions

- **Regenerate**: Regenerate the diff files.
- **Export**: Export the diff files.
