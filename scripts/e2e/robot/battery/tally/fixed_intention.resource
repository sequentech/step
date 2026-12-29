# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    The voters and the paper count shared by every row of the tally family.
...
...              Nine voters choose a mayor among Alice, Bob and Carol.
...              North: three prefer Alice only, one prefers Bob only.
...              South: one prefers Alice only, two prefer Bob only, two prefer Carol then Bob.
...              Under plurality each voter marks their first preference; under instant runoff
...              each voter ranks their whole order. A paper count for South records
...              Alice 0, Bob 2, Carol 0.
...
...              Hand count, plurality, every weight 1: North Alice 3, Bob 1; South Alice 1, Bob 2,
...              Carol 2; together Alice 4, Bob 3, Carol 2. With the paper count Bob has 5.
...              With North weighted 3: North Alice 9, Bob 3; together Alice 10, Bob 5, Carol 2.
...              Instant runoff, every weight 1: round 1 Alice 4, Bob 3, Carol 2; Carol is
...              eliminated and both her ballots move to Bob; round 2 Alice 4, Bob 5, so Bob wins.
...              Instant runoff, North weighted 3: round 1 Alice 10 of 17 weighted votes, a majority.

*** Variables ***
@{NORTH VOTERS}    Alice    Alice    Alice    Bob
@{SOUTH VOTERS}    Alice    Bob    Bob    Carol>Bob    Carol>Bob
&{SOUTH PAPER COUNT}    Alice=0    Bob=2    Carol=0
