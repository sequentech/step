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

### Publish History

The table lists every publication. **Status** says what can be done with each one:

- **Generating**, shown as a progress bar with what is being done: its ballots are being prepared.
- **Not published**: its ballots are ready, and you can still publish it.
- **Published**: it was published on the date shown.
- **Replaced**: a later publication took its place, so it can't be published anymore.
- **Failed**: its ballots couldn't be generated. Hover over the status to see the reason.
- **Not generated**: it has no ballots, and no task is preparing them.

Only publications with ballots can be previewed.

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

**Start Election**, or resuming a paused Election Event, opens only the
Elections that have published ballots, so no voter signs in to an Election with
no ballot. It leaves the other Elections as they were and lists them, each with
the reason. Once an Election's ballots are published, start it from its own
Publish tab. If no Election would open, because none has published ballots or
those that have stay closed, the Election Event doesn't start. Elections whose
voting is already open are left as they are.

---

## Publish Changes / Preview

Changing settings in the Admin Portal will not apply them until they have been published. Publishing changes is done by selecting **Publish Changes** in the Publish tab.

Publishing the whole Election Event needs the `publish-write` permission. A role
with only `publish-election-write` publishes each Election on its own, from the
Election's Publish tab, and this tab doesn't offer **Generate Publication** or
**Publish Changes** to it.

### Elections whose keys aren't ready

An Election's ballots are only published with the public key of its keys
ceremony. When some Elections of the Election Event have finished their keys
ceremony and others haven't, **Generate Publication** on this tab leaves out
the Elections whose keys aren't ready and lists them, each with the reason:

- **No keys ceremony**: the Election Event runs its keys ceremonies manually,
  and the Election has none yet.
- **Keys ceremony not finished**: the Election's keys ceremony hasn't completed
  with a verified public key.

Publishing that publication publishes the other Elections. Once a left-out
Election's keys ceremony has finished, generate the Election Event's
publication again, or publish the Election from its own Publish tab. An
Election whose voting has started on published ballots is never left out. If a
left-out Election starts voting on published ballots before you publish,
**Publish Changes** refuses the publication and names that Election, so those
ballots stay published: generate the publication again.

When no Election's keys are ready, the publication includes every Election. It
serves the design review, but **Publish Changes** refuses it until the keys
ceremonies have finished.

### Steps to Publish Changes

1. Select **Publish Changes**.
2. Confirm with your second factor, the code from your authenticator app or your passkey (sensitive operations ask for it again).
3. Review the changes.
4. (Optional) Select **Preview** to open the Voting Portal changes in a separate tab (per Area).
5. Select **Publish Changes** again to apply the changes.

### Publish Later

Generating the ballots of a large Election Event can take several minutes. The
review screen shows the progress, and you can leave it: the task keeps running.

To publish the result later:

1. In **Publish History**, find the publication with the status **Not published**.
2. Select its publish icon, **Publish these changes**. You may need to confirm with your second factor.
3. Review the changes. The screen says when the publication was created: changes made after that are not included. To include them, select **Regenerate**.
4. Select **Publish Changes**.

Nothing is published from the list itself: publishing always goes through the
review, with the same permissions and signatures as **Publish Changes**.

Publishing a publication replaces the ones created before it that include any
of the same Elections. A publication created after it stays available. A
publication can't be published once a later one with any of the same Elections
is already published, because that would bring back older ballots.

A publication of the whole Election Event also can't be published while a later
one is published for any Election, because that Election would be left without
ballots. Select **Regenerate** to publish the latest changes.

If publishing needs signatures, an older publication can't be published, or
design published, while a later one for the same Election or Election Event is
waiting for them. Cancel the later one's request first. Publishing a later
publication cancels the requests of the ones that can't be published any more.

### Additional Actions

- **Regenerate**: Regenerate the diff files.
- **Export**: Export the diff files.
