---
id: election_management_election_event_scheduled_events
title: Scheduled Events
---

<!--
-- SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->


Schedule lifecycle actions at explicit local times and zones. Start with
[Timezones and schedules](./17-timezones-and-schedules.md) for conversion,
CSV imports and timezone-rule changes. For voting authorization and retained
signed close deadlines, read
[Scheduled openings and closings with signatures](./18-signed-scheduled-transitions.md).

### Viewing and editing Scheduled Events

The list shows schedules for the selected Election Event. Clicking a row keeps
that list in place. Use the pencil to edit a schedule or the trash action to
remove it. Completed lockdown transitions remain in the electoral log.

### Scheduling the end of lockdown

A start or end of lockdown applies to the whole election event. During lockdown,
ordinary schedule edits, CSV imports, and timezone recomputations are disabled.
An operator with `scheduled-event-write`, `election-state-write` and access to every election can use
**Schedule end of lockdown** in the banner to choose a future date and time.
If an end is already pending, use **Replace scheduled end** to choose a new
time or **Cancel scheduled end** to keep the event locked. This also applies
to an overdue end that the scheduler has yet to run. If the banner reports
invalid or ambiguous pending ends, choose **Cancel all pending lockdown ends**,
then schedule one new end. Cancellation leaves the active lockdown and its
history intact. The scheduler records the transition in the electoral log
when it lifts lockdown.

### Who can schedule events

Every scheduled event type in this form changes the state of an election or of the Election Event when it runs: it opens or closes voting, locks or unlocks it, or allows the tally or the initialization report. Scheduling one therefore needs, besides `scheduled-event-write`:

- `election-state-write`, the permission of the election status actions, and
- a recent login at the Gold level. If yours is not, saving the schedule takes you through a new login first; then save it again.

**Lock down now**, **End lockdown now** and the lockdown banner's actions need the same. Importing a schedule file needs `election-state-write` too.

### Adding a Scheduled Event

- Select **Add**.
- Select a **Scheduled Event Type**.
- Select an **Election**.  
  - If no Election is selected, the Scheduled Event will apply to the Election Event and all related Elections.
- For **Start Voting Period** or **End Voting Period**, select one or more **Voting Channels**: Online, Kiosk, Early voting, or Telephone voting. Online and Kiosk are selected by default.
  - All four channels are always available in the form. When the schedule runs, it changes only channels enabled for each targeted election.
  - Existing schedules with no channel selection (or an empty selection in the payload) use Online and Kiosk for both start and end. Editing or exporting/importing a schedule preserves its channel selection.
- Select the **local date and time** and **timezone**. Review the converted
  instant and any daylight-saving or signing-outcome notices before saving.

> **Note:**  
> - Start Date and Time for **Start Voting Period** is the time the voting period starts.
> - Start Date and Time for **Stop Voting Period** is the time the voting period ends.  

How these schedules combine with starting and stopping voting by hand, the
grace period and early voting: [When Ballots Are Accepted](../03-election/07-election_management_election_ballot-acceptance.md).



### Timezone settings

Configure at least one IANA timezone on the election event and choose its primary
zone from that list. Each Post can select a configured zone or inherit the
primary. The server checks these settings for saves and imports, including direct
Hasura writes. Alternative names such as `US/Eastern` are stored as their
canonical names (`America/New_York`); abbreviations such as `EST` are rejected.
A zone assigned to a Post cannot be removed until that Post selects another zone
or inherits the primary.

Older events without timezone settings use UTC. Existing legacy settings are not
rewritten by unrelated saves. If a concurrent event save or scheduled transition
holds the settings lock, a Post timezone change is refused with a retry message;
save again after that operation finishes. A refusal leaves the stored settings
unchanged.
