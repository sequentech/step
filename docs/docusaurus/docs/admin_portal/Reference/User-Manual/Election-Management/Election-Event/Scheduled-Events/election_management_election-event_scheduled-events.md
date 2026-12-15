---
id: election_management_election_event_scheduled_events
title: Scheduled Events
---



This is a placeholder page for the section: Scheduled Events.

Content will be added here soon.

How Start and End Voting Period schedules combine with starting and stopping voting by hand and the grace period: [When Ballots Are Accepted](../../Election/Ballot-Acceptance/election_management_election_ballot-acceptance.md).

## Who can schedule events

Every scheduled event type in this form changes the state of an election or of the Election Event when it runs: it opens or closes voting, locks or unlocks it, or allows the tally or the initialization report. Scheduling one therefore needs, besides `scheduled-event-write`:

- `election-state-write`, the permission of the election status actions, and
- a recent login at the Gold level. If yours is not, saving the schedule takes you through a new login first; then save it again.

The date must be in the future. To make one of these changes now, use the election status actions instead.
