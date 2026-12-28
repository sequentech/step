---
id: velvet_plurality_at_large
title: Plurality at Large Algorithm
sidebar_position: 9
---

<!--
SPDX-FileCopyrightText: 2025 Sequent Tech <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Plurality at Large Algorithm

The Plurality at Large algorithm is a multi-winner electoral system where voters can select multiple candidates, and the candidates with the most votes win.

## Algorithm Overview

*Documentation to be added.*

## Key Features

*Documentation to be added.*

## Implementation Details

### Location

**File**: `/packages/velvet/src/pipes/do_tally/counting_algorithm/plurality_at_large.rs`

### Core Structures

*Documentation to be added.*

### Algorithm Flow

*Documentation to be added.*

### Winner Determination

The candidates with the most votes win, as many as the contest's
`winning_candidates_num`; the explicit blank and explicit invalid options
never win. When more candidates tie for the last seats than there are seats
left, the candidates with more votes are elected and the contest's
tie-breaking policy settles the tie: `random` (the default) draws the seats
by a recorded lot, `external-procedure` leaves them empty and records the
tie as pending. Area and aggregate breakdowns follow the same rule. See
[Ties and lots](02-pipes.md#ties-and-lots). Before this rule the
alphabetically first names among the tied candidates won.

A contest nobody voted in ties all its candidates at zero votes, and that tie
is settled like any other: by lot under `random`, and left pending (the
tally pauses) under `external-procedure`. Under `external-procedure` the
tally pauses only for the contest's own tie: a tie in an area, aggregate,
tally sheet or channel breakdown keeps its seats empty and pending, and is
not offered for resolution. Once the administrator resolves the contest's
tie, the rerun applies that decision to every breakdown that ties the same
candidates; a breakdown's tie among other candidates stays pending. A rerun of the tally session keeps the
candidates a lot drew for the same tie, and draws a new or changed tie from
its own fresh seed ([Draws carried from an earlier
run](02-pipes.md#draws-carried-from-an-earlier-run)).

### Result Calculation

*Documentation to be added.*

### Edge Cases

*Documentation to be added.*

## Testing

*Documentation to be added.*

## Usage Example

*Documentation to be added.*

## Performance Considerations

*Documentation to be added.*

## References

*Documentation to be added.*
