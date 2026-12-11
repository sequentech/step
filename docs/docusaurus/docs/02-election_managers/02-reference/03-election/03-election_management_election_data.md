---
id: election_management_election_data
title: Data
description: "Manage data related to the Election. This tab allows configuration of core settings for an individual Election, similar in structure to the Election Event Data tab but scoped to this specific…"
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

## 1. General

Manage data related to the Election. This tab allows configuration of core settings for an individual Election, similar in structure to the Election Event Data tab but scoped to this specific Election.

- **General**: Set up basic details and multilingual names.
- **Dates**: The voting period isn't set in this tab but with scheduled events: see [Dates](#dates).
- **Language**: Define supported and default languages.
- **Voting Channels Allowed**: Specify applicable voting methods.
- **Ballot Design**: Manage presentation and ordering of contests and audit options.
- **Receipts**: Configure how voters receive confirmation or receipts.
- **Image**: Upload an image associated with this Election.
- **Advanced Configuration**: Import advanced settings and define vote limits, confirmations, and permissions.

More information on each section is available below.

---

## General

Setup basic details and configure multilingual names for this Election. This mirrors the Election Event “General” section but applies only to the current Election.

- **Languages Tabs**: Configure how this Election appears in different languages in the Voting Portal.
- **Name**: Enter the official name of the Election.
- **Alias (optional)**: Specify an internal alias for display in side menus.
- **Description (optional)**: Provide a description to clarify the purpose or scope of this Election.

---

## Dates

The voting period of an Election is set with **Start Voting Period** and
**End Voting Period** [scheduled events](../02-election-event/12-election_management_election-event_scheduled-events.md),
for this Election or for the whole Election Event. How they combine with
starting and stopping voting by hand, the grace period and early voting:
[When Ballots Are Accepted](./07-election_management_election_ballot-acceptance.md).

---

## Language

Manage language options for this Election. Similar to Election Event, but scoped per Election.

- **Define Languages**: Select which languages are enabled for this Election via radio buttons.
- **Set Default Language**: Mark one language as default by selecting “Default” next to it.
- Note: Available languages here are constrained by the Election Event’s language settings.

---

## Ballot Design

Manage presentation of ballot elements for this Election.

- **Audit Button Display Options**: Toggle whether the “Audit Ballot” button appears in the Voting Portal.
- **Presentation Contests Order**:  
  - **Random**: Contests appear in a random order for each voter session.  
  - **Alphabetical**: Contests are listed alphabetically by name.  
  - **Custom**: Manually reorder contests. When “Custom” is selected, a drag-and-drop or similar interface appears to arrange contests in the desired sequence.
- **Enable slates** (Optional): Lets voters select a named slate and still change any contest, including Independent candidates. When it is on, the Election's slates appear in the tree under the Election, with **Create a Slate**. Turning it off on an Election that has slates asks first and deletes the slates when you save.
- **Mobile candidate lists**: Shown when slates are enabled. **Collapsed** (default) or **Expanded**: how each slate's candidate list first appears on phones. Voters can still open or close any list, and wider screens always show every candidate.
- See [Slate Configuration](../14-slates-configuration.md) for the slate pages and the rules slates must follow.
- **Additional Design Settings** (if applicable):  
  - Logo, CSS overrides, or other display options (depending on system capabilities).  
  - Receipt format settings may be covered under “Receipts” if separate.

---

## Voting Channels Allowed

Specify which voting channels (methods) are applicable for this Election.

- Use radio buttons or checkboxes to enable/disable channels (e.g., Online, EARLY_VOTING, Kiosk, Paper).
- Only the selected channels will accept votes in this Election.
- **EARLY_VOTING**: Enables an early voting period for voters assigned to Areas where the area policy "Early Voting" is enabled. This appears only if the channel is allowed at the Election Event level.
  - When the Election Event starts the **EARLY_VOTING** channel (Publish tab), only voters in eligible Areas can vote early.
  - The **Online** channel governs Early Voting lifecycle: starting or closing Online will automatically close Early Voting; Early Voting cannot be started once Online has been started.
- **Kiosk**: In-person voting at kiosks; its status is independent from Online/Early Voting.
- Which ballots each channel accepts, and when: [When Ballots Are Accepted](./07-election_management_election_ballot-acceptance.md).
- If a channel that has already been started is later manually disallowed in this section, no immediate action is taken; action buttons remain disabled until the channel is allowed again.

---

## Receipts

Configure how voters receive confirmation of their vote for this Election.

- **Receipt Method**: Choose whether voters receive an on-screen confirmation, email receipt, SMS receipt, or a combination (depending on system capabilities).
- **Audit Support**: Enable or disable voter’s ability to verify encryption (if separate from Ballot Design audit button).
- **Customization**: If system allows, configure templates or text shown on receipts.

---

## Image

Upload an image to be displayed within the system for this Election (e.g., a logo or banner).

- **Upload**: Drag and drop or select a `.png` (or supported format) file.
- **Preview**: After upload, preview how the image appears in the portal or admin interface.
- **Optional**: If no image is needed, this section can be left blank.

---

## Advanced Configuration

Import advanced settings for this Election and define vote limits, confirmations, and permission labels.

- **Cast Vote Confirmation Modal**:  
  - Toggle display of a confirmation dialog before finalizing a vote.  
  - If enabled, configure the confirmation text or warning message.

- **Number of Allowed Votes**:  
  - Specify how many times a voter may revote (e.g., allow re-submissions up to N times).  
  - If unlimited revotes are not permitted, set the maximum count here.

- **Grace Period**:  
  - **Grace Period Policy**: **No grace period** (default) or **Grace period without alert**.  
  - **Grace period in seconds**: how long after voting closes Online ballots from voters who signed in before the close are still accepted.  
  - When it applies: [When Ballots Are Accepted](./07-election_management_election_ballot-acceptance.md#the-grace-period).

- **Permission Label**:  
  - Assign a permission label to this Election, controlling which Admin Portal users can access/manage this Election.  
  - Only users who carry the label see or modify this Election and its contests, candidates, ballot styles, publications, results and tally data. Elections without a label are visible to every admin user of the tenant.  
  - You can only assign a label that your own user carries. Admin users have no permission labels by default, so add the label to your user first (see [Assigning a Permission Label](#assigning-a-permission-label)).

- **Upload Advanced Configuration** (Optional):  
  - Drag and drop a configuration file (e.g., JSON or system-specific format) to apply pre-defined advanced settings.  
  - This may include settings like contest encryption policies, custom validations, or integrations.

- **Start Screen Title Policy**

  - Set the title of the Start Screen (Voting Portal) to either the election title or the Election Event Title. The default value is the Election title.
  
- **Consolidated Report Policy**
  - If `Generate` option is selected, consolidated election results for all areas will be generated in the Tally.
  
- **Decline to Vote Policy**
  - Set to **Enabled** to offer voters a **Decline to Vote** option on the Start Screen for the entire Election across all contests.
  - Set to **Disabled** (default) to hide the option.
  - This setting appears only when the Election Event uses the **Multiple Contests** encryption policy.
  - See [Decline to Vote Policy](../07-decline-to-vote.md) for full configuration, voter flow, and results behavior.

- **Blank Ballots Policy**
  - Set to **Enabled** to report ballots left empty in every contest as a distinct **Total Blank Ballots** figure, separate from Decline to Vote and from per-contest blank votes.
  - Set to **Disabled** (default) to leave this figure unavailable.
  - This setting appears only when the Election Event uses the **Multiple Contests** encryption policy. There is no voter-facing button — blank is inferred when the voter leaves every contest empty during normal voting.
  - See [Blank Ballots](../09-blank-ballots.md) for full configuration, voter flow, and results behavior.

- **Voting Screen Back Button Policy**
  - Controls where the **Back** button on the first voting screen takes the voter.
  - Set to **Go to the election selection screen** (default) to keep the previous behavior.
  - Set to **Go to the election start screen** to return the voter to the Election's Start Screen, where the ballot is reset to its initial state. Recommended when [Decline to Vote](../07-decline-to-vote.md) is enabled, so the decline option remains reachable from the voting screen.
---

### Assigning a Permission Label

An admin user can only give an Election a permission label that their own user carries. Admin users have no permission labels by default, so the first time a label is used:

1. Go to **Users and Roles** → **Users**, edit your own user, add the label in **Permission Label** and save. This requires the `user-write` and `permission-label-write` permissions. When you edit your own user, the Admin Portal refreshes your session, so the new label applies right away.
2. Open the Election's **Data** tab, expand **Advanced Configuration**, enter the same label in **Permission Label** and select **Save**.
3. Add the label to every other admin user who must keep access to this Election.

:::warning
If you save a label that your own user does not carry, the Admin Portal first shows **Element updated** with an **Undo** option and, a few seconds later, the error **check constraint of an insert/update permission has failed**. The label is not saved. Add the label to your own user (step 1) and save the Election again.
:::

Once an Election carries a label, admin users without that label no longer see it, or its contests, candidates and results, in the Admin Portal. This includes admin users with no labels at all, so make sure at least one admin user carries every label in use.

### Notes & Best Practices

- Many settings here depend on or inherit from Election Event configurations (e.g., available languages, global voting channels). Always verify consistency between the Election Event and individual Election settings.
- Before enabling advanced options (e.g., revote limits, permission labels), ensure you understand their impact on voter experience and security.
- Use descriptive names and aliases to help administrators quickly identify Elections in multi-election events.
- Test changes in a staging environment when possible, especially for advanced configurations or ballot design modifications.
