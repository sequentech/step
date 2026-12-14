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
Election, the Election's scheduled close and its grace period. This page
explains how these settings combine.

## Channels and their status

Each Election has a status per voting channel: **Not started**, **Open**,
**Paused** or **Closed**. A ballot counts for the channel the voter signed in
through: **Online** (the Voting Portal) or **Kiosk** (the onsite portal). The
channel must also be enabled for the Election.

The status changes in three ways:

- **By hand, per Election**: Start, Pause and Stop on the Election's Publish
  tab.
- **By hand, for the whole Election Event**: Start, Pause and Stop on the
  Election Event's Publish tab. Start and Stop change every Election, except those already in
  the new status: an Election stopped by hand earlier keeps the time it was
  stopped. Pause changes only the Election Event's status, not the Elections'.
- **By a scheduled event**: a Start Voting Period opens Online (and Kiosk, when
  the schedule is for one Election), and an End Voting Period closes Online.

A ballot is checked against the status its channel has when the ballot
arrives. A Start Voting Period date doesn't let ballots in by itself: the
channel must be Open. For Online, the scheduled close also limits ballots, as
described below.

## The scheduled close

An Election's **scheduled close** is the date of its own End Voting Period
scheduled event. Archived schedules don't count.

An End Voting Period for the whole Election Event (no Election selected)
closes Online in each Election when it runs. For an Election without a
scheduled close of its own, its date also decides the grace period (see
below). Until the schedule runs, that date alone doesn't stop open voting.

## Online ballots

| Online status when the ballot arrives | Before the scheduled close, or with no scheduled close | After the scheduled close |
| --- | --- | --- |
| Open | Accepted | Refused, unless the grace period applies |
| Paused | Refused | Refused |
| Not started | Refused | Refused |
| Closed | Refused, unless the grace period applies (only without a scheduled close) | Refused, unless the grace period applies |

With an Election's own scheduled close, reopening voting after it doesn't
accept ballots again once the grace period has passed.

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

1. The voter signed in before the close. When the close is a scheduled close
   or an Election Event End Voting Period, signing in at that exact time still
   counts.
2. The ballot arrives within the grace period after the close. When the close
   is a scheduled close or an Election Event End Voting Period, it can arrive
   at the close plus the grace period exactly; when it is the time Online was
   stopped, it must arrive before that.
3. Online voting was running at the close: started before it and not paused
   since.

Which close counts:

| The Election has | The close is | So there is no grace period when Online was |
| --- | --- | --- |
| Its own scheduled close | that date | stopped by hand before it, paused at it, resumed or started after it, or never started |
| No scheduled close of its own, but an Election Event End Voting Period | the date of the Election Event's End Voting Period that closed voting (with several, the latest one at or before the time Online was stopped, or else the earliest) | the same as above |
| Neither | the time Online was stopped | paused when it was stopped, or never started |

## Kiosk ballots

A Kiosk ballot is accepted only while Kiosk is Open for the Election. Kiosk
has no grace period.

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
| Only an Election Event End Voting Period at 12:00; Online stopped by hand at 11:58 | Refused |
| No schedule; Online stopped by hand at 11:58 | Accepted (until 12:03) |
| No schedule; Online paused at 11:30, stopped at 11:58 | Refused |
