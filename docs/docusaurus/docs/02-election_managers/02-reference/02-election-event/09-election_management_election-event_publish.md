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

### Table Options

- **Columns**: Enable or disable specific columns for display.
- **Add Filter**: Create text filters for the table by column.

### Actions

**Any action performed in this tab will effect all Elections associated with the Election Event.**

- **Start Election**: Begin the Election Event.
- **Pause**: Temporarily halt the Election Event.
- **Stop Election**: End the Election Event.
- **Publish Changes**: Apply any changes to this Election Event.  

**Start Election**, or resuming a paused Election Event, opens only the
Elections that have published ballots, so no voter signs in to an Election with
no ballot. It leaves the other Elections as they were and lists them, each with
the reason. Once an Election's ballots are published, start it from its own
Publish tab. If no Election has published ballots, the Election Event doesn't
start. Elections whose voting is already open are left as they are.

---

## Publish Changes / Preview

Changing settings in the Admin Portal will not apply them until they have been published. Publishing changes is done by selecting **Publish Changes** in the Publish tab.

Publishing the whole Election Event needs the `publish-write` permission. A role
with only `publish-election-write` publishes each Election on its own, from the
Election's Publish tab, and this tab doesn't offer **Generate Publication** or
**Publish Changes** to it.

### Steps to Publish Changes

1. Select **Publish Changes**.
2. Confirm with your second factor, the code from your authenticator app or your passkey (sensitive operations ask for it again).
3. Review the changes.
4. (Optional) Select **Preview** to open the Voting Portal changes in a separate tab (per Area).
5. Select **Publish Changes** again to apply the changes.

### Additional Actions

- **Regenerate**: Regenerate the diff files.
- **Export**: Export the diff files.
