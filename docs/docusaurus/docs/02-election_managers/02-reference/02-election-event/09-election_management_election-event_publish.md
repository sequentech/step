---
id: election_management_election_event_publish
title: Publish
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->


To commit any changes to an Election Event, they must be published using this tab. Additionally, you can start, pause, and stop Election Events here.

All publications and their respective changes can be viewed in the table using the "eye" icon.

### Publication Status

The **Status** column shows where each publication is:

- **Not published**: Its ballots are ready, but voters don't have them yet. It can be reviewed and published at any time.
- **Published**: Voters have these ballots now.
- **Replaced**: A later publication took its place.
- **A progress bar**: Its ballots are being generated.
- **Failed**: Its ballots couldn't be generated. Hover over the status to see the reason.
- **Not generated**: Its ballots were never generated, and no task is generating them.

### Publication Actions

- **Eye icon**: See the changes of the publication, or its progress while its ballots are being generated.
- **Preview**: Open the ballots in the Voting Portal.
- **Publish these changes**: Review a publication that isn't published yet, and publish it.

### Toolbar

The buttons above the table are icons. Hover over one to see what it does.

### Table Options

- **Columns**: Enable or disable specific columns for display.
- **Add Filter**: Create text filters for the table by column.

### Actions

**Any action performed in this tab will effect all Elections associated with the Election Event.**

- **Start Election**: Begin the Election Event.
- **Pause**: Temporarily halt the Election Event.
- **Stop Election**: End the Election Event.
- **Publish Changes**: Apply any changes to this Election Event.  

Start and Stop change the selected channel in every Election except those where it is already in the new status, which keep it as it is. Starting or stopping Online also closes Early voting that has started, in every Election. Pause changes only the Election Event's status. What each status means for ballots: [When Ballots Are Accepted](../03-election/07-election_management_election_ballot-acceptance.md).

---

## Publish Changes / Preview

Changing settings in the Admin Portal will not apply them until they have been published. Publishing changes is done by selecting **Publish Changes** in the Publish tab.

### Steps to Publish Changes

1. Select **Publish Changes**.
2. Enter your password (sensitive operations are password protected).
3. Wait while the ballots are generated. The screen shows the progress, and you can leave it: generation continues, and the publication stays in the list.
4. Review the changes.
5. (Optional) Select **Preview** to open the Voting Portal changes in a separate tab (per Area).
6. Select **Publish Changes** again to apply the changes.

### Publish a Saved Change Later

A publication is saved once its ballots are generated, so you can publish it another day:

1. In the list, select **Publish these changes** on a publication with the status **Not published**.
2. Enter your password if you signed in a while ago.
3. Review the changes. The screen shows when the ballots were created.
4. Select **Publish Changes**.

The ballots are published as they were generated. To include changes made to the settings since then, select **Regenerate**.

A saved publication can't be published after a newer one was published for the same elections, because voters would get older ballots. A saved publication of the whole election event also can't be published while a newer one is published for any election, because that election would be left without ballots. The newer publications that are still waiting stay in the list.

### Additional Actions

- **Regenerate**: Regenerate the ballots with the current settings.
- **Export**: Export the diff files.
