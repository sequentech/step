---
id: election_management_election_ballot_acceptance
title: When Ballots Are Accepted
---

<!--
-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

The server decides whether to accept a ballot when the voter submits it. It
looks at the voting channel the voter used, that channel's status in the
Election, the Election's scheduled close, its grace period and, with Seal at
close, its ballot box seal. This page explains how these settings combine.

The Voting Portal lets a voter start a ballot only while voting is open for
them. A voter who started before the close can still submit during the grace
period.

## Channels and their status

Each Election has a status per voting channel: **Not started**, **Open**,
**Paused** or **Closed**. A ballot counts for the channel the voter signed in
through:

| Channel | Voters sign in through |
| --- | --- |
| Online | the Voting Portal |
| Kiosk | the onsite (kiosk) portal |
| Telephone voting | the telephone (IVR) system |
| Early voting | the Voting Portal, before Online starts (see [Early voting](#early-voting)) |

The channel must also be enabled in the Election's
[Voting Channels Allowed](./03-election_management_election_data.md#voting-channels-allowed).

The status changes in three ways:

- **By hand, per Election**: Start, Pause and Stop on the Election's
  [Publish](./05-election_management_election_publish.md) tab.
- **By hand, for the whole Election Event**: Start, Pause and Stop on the
  Election Event's [Publish](../02-election-event/09-election_management_election-event_publish.md)
  tab. Start and Stop change every Election, except those already in
  the new status: an Election stopped by hand earlier keeps the time it was
  stopped. Start also leaves out the Elections it can't open, such as those
  without published ballots, and lists them with the reason (see that page).
  Pause changes only the Election Event's status, not the Elections'.
- **By a [scheduled event](../02-election-event/12-election_management_election-event_scheduled-events.md)**:
  a Start Voting Period opens the selected channels that are Not started or
  Paused, and an End Voting Period closes the selected channels that are Open
  or Paused. A schedule never reopens closed voting and only changes channels
  enabled in each Election. With Seal at close, an End Voting Period also
  closes a selected channel that never started, when another enabled channel
  of the Election ran.

A ballot is checked against the status its channel has when the ballot
arrives. A Start Voting Period date doesn't let ballots in by itself: the
channel must be Open. For Online, the scheduled close also limits ballots,
as described below.

## The scheduled close

An Election's **scheduled close** is the date of its own End Voting Period
scheduled event that includes Online, or, without one, the date of the
Election Event's End Voting Period (no Election selected) that includes
Online. A schedule with no channel selection counts as Online and Kiosk.
Archived schedules don't count, except for a signed close (see below).

A close signed by a configuration approval also counts, and the earlier of the
two applies. A signed close stays in effect when its schedule is archived. When closing signatures are required and an unsigned close can't
run as system, only the signed close counts. See
[Scheduled openings and closings with signatures](../02-election-event/18-signed-scheduled-transitions.md).

## Online ballots

| Online status when the ballot arrives | Before the scheduled close, or with no scheduled close | After the scheduled close |
| --- | --- | --- |
| Open | Accepted | Refused, unless the grace period applies |
| Paused | Refused | Refused |
| Not started | Refused, except [Early voting](#early-voting) | Refused |
| Closed | Refused, unless the grace period applies (only without a scheduled close) | Refused, unless the grace period applies |

Reopening voting after the scheduled close doesn't accept ballots again once
the grace period has passed.

## The grace period

The grace period lets voters who signed in before voting closed finish and
submit their ballot. Set it in the Election's **Data** tab, under
**Advanced Configuration**:

- **Grace Period Policy**: **No grace period** (default) or **Grace period
  without alert**.
- **Grace period in seconds**: how long after the close ballots are still
  accepted.

It applies only to Online ballots. A ballot is accepted in the grace period
when all of these hold:

1. The voter signed in before the close. With a scheduled close, signing in
   at that exact time still counts.
2. The ballot arrives within the grace period after the close. With a
   scheduled close, it can arrive at the close plus the grace period exactly;
   without one, it must arrive before that.
3. Online voting was running at the close: started before it and not paused
   since.

Which close counts:

| The Election has | The close is | So there is no grace period when Online was |
| --- | --- | --- |
| A scheduled close | that date | stopped by hand before it, paused at it, resumed or started after it, or never started |
| No scheduled close | the time Online was stopped | paused when it was stopped, or never started |

With Seal at close, the ballot box seal can end the grace period earlier: see
[Ballot box seal](#ballot-box-seal).

## Early voting

Early voting lets voters in Areas whose **Early Voting** policy allows it vote
Online before Online voting starts. An Online ballot is accepted as an early
vote while:

- the voter's Area allows early voting,
- Early voting is Open for the Election,
- Online is Not started for the Election, and
- the scheduled close (its own, the Election Event's or a signed one), if
  there is one, hasn't passed.

The grace period doesn't extend early voting.

Kiosk and Telephone voting ballots never count as early votes: those channels
must be Open themselves.

Starting or closing Online, by hand, for the whole Election Event or by a
schedule, also closes Early voting that has started; Early voting that never
started stays Not started. With Seal at close, an enabled Early voting that never
started holds the ballot box seal until you close it: see
[Ballot box seal](#ballot-box-seal). Early voting can't start once Online has
started, and a single Start Voting Period can't open Online and Early voting
together.

## Kiosk and Telephone voting ballots

A Kiosk or Telephone voting ballot is accepted only while that channel is Open
for the Election. When a configuration approval signed a close for that
channel, ballots stop at that time even if the scheduler hasn't closed the
channel yet. These channels have no grace period.

## Ballot box seal

With the Ballot Box Seal Policy set to **Seal at close**, each ballot box gets
a seal deadline when the Election closes: the close time, plus the grace period
when Online actually ran. A ballot is refused once that deadline has passed,
even if the scheduled close and the grace period would allow it. Closed voting
can't start again. See [Ballot box seal](../02-election-event/20-ballot-box-seal.md).

## Examples

Grace period of 5 minutes. The close is at 12:00, and the ballot arrives at
12:02 from a voter who signed in at 11:50.

| What happened | Result |
| --- | --- |
| Own scheduled close at 12:00; Online was open and the schedule closed it | Accepted |
| Own scheduled close at 12:00; Online is still open | Accepted |
| Own scheduled close at 12:00; Online stopped by hand at 11:58 | Refused (from 11:58 on) |
| Own scheduled close at 12:00; Online paused at 11:30, then closed by the schedule | Refused |
| Own scheduled close at 12:00; Online paused at 11:30, resumed at 12:01 | Refused |
| Own scheduled close at 12:00; Online never started | Refused |
| Own scheduled close at 12:00; the voter signed in at 12:01 | Refused |
| Own scheduled close at 12:00; the ballot arrives at 12:06 | Refused |
| Only an Election Event End Voting Period at 12:00, which closed Online | Accepted |
| Only an Election Event End Voting Period at 12:00; Online stopped by hand at 11:58 | Refused (from 11:58 on) |
| No schedule; Online stopped by hand at 11:58 | Accepted (until 12:03) |
| No schedule; Online paused at 11:30, stopped at 11:58 | Refused |
