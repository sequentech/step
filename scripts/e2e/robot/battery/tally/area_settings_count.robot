# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Each area tally setting and each paper-count channel, one at a time, counted by velvet.
...
...              The voters are the fixed ones of the tally family (fixed_intention.resource), so
...              each case changes one setting against the family's plain rows F01 and F13.
Resource         fixed_intention.resource
Library          VelvetCount.py
Test Teardown    Remove the count's working files
Test Tags        lane-core

*** Test Cases ***
Velvet counts every ballot of an area without tally settings once
    [Tags]    scope:area.annotations    layer:tally-behaviour
    Given a plurality contest with the fixed voters in North and South side by side
    When the count runs
    Then the weight velvet applied to North is 1
    And the results of North alone read Alice 3, Bob 1, Carol 0
    And the contest totals read Alice 4, Bob 3, Carol 2

Velvet gives an instant-runoff area set to process all ballots its own candidate totals
    [Tags]    scope:area.annotations    layer:tally-behaviour
    Given an instant-runoff contest with the fixed voters in North and South side by side
    And North uses the area tally operation process-ballots-all
    When the count runs
    Then the results of North alone read Alice 3, Bob 1, Carol 0
    And the results of South list no candidate totals
    And the contest totals read Alice 4, Bob 5, Carol 0

Velvet hides the candidate totals of a plurality area set to skip candidate results
    [Tags]    scope:area.annotations    layer:tally-behaviour
    Given a plurality contest with the fixed voters in North and South side by side
    And South uses the area tally operation skip-candidate-results
    When the count runs
    Then the results of South list no candidate totals
    And the results of North alone read Alice 3, Bob 1, Carol 0
    And the ballots counted for the contest are 9 valid out of 9

Velvet refuses the aggregate results operation for a plurality area
    [Tags]    scope:area.annotations    expected-refusal    layer:expected-refusal
    Given a plurality contest with the fixed voters in North and South side by side
    And South uses the area tally operation aggregate-results
    Then the count is refused with a message containing "is not supported for PluralityAtLarge at Area level"

Velvet refuses the aggregate results operation for an instant-runoff area
    [Tags]    scope:area.annotations    expected-refusal    layer:expected-refusal
    Given an instant-runoff contest with the fixed voters in North and South side by side
    And South uses the area tally operation aggregate-results
    Then the count is refused with a message containing "is not supported for InstantRunoff at Area level"

Velvet reports a parent area's roll-up of its children
    [Tags]    scope:area    layer:tally-behaviour
    Given a contest electing one of Alice, Bob and Carol by plurality-at-large
    And the areas North and South are children of Region
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the count runs
    Then the Region roll-up of its child areas reads Alice 4, Bob 3, Carol 2
    And the results of Region alone read Alice 0, Bob 0, Carol 0

Velvet reports an approved IN_PERSON paper count under its own channel
    [Tags]    scope:tally_sheet    layer:tally-behaviour
    Given a plurality contest with the fixed voters in North and South side by side
    And South has an approved IN_PERSON tally sheet counting    &{SOUTH PAPER COUNT}
    When the count runs
    Then the IN_PERSON tally sheet breakdown of the contest is    &{SOUTH PAPER COUNT}
    And the contest participation by channel is    ONLINE=9    IN_PERSON=2
    And the contest totals read Alice 4, Bob 5, Carol 2

Velvet reports approved PAPER and POSTAL counts under separate channels
    [Tags]    scope:tally_sheet    layer:tally-behaviour
    Given a plurality contest with the fixed voters in North and South side by side
    And South has an approved PAPER tally sheet counting    Alice=0    Bob=2    Carol=0
    And South has an approved POSTAL tally sheet counting    Alice=1    Bob=0    Carol=0
    When the count runs
    Then the PAPER tally sheet breakdown of the contest is    Alice=0    Bob=2    Carol=0
    And the POSTAL tally sheet breakdown of the contest is    Alice=1    Bob=0    Carol=0
    And the contest participation by channel is    ONLINE=9    PAPER=2    POSTAL=1
    And the contest totals read Alice 5, Bob 5, Carol 2

*** Keywords ***
A plurality contest with the fixed voters in North and South side by side
    A contest electing one of Alice, Bob and Carol by plurality-at-large
    The fixed voters in North and South side by side

An instant-runoff contest with the fixed voters in North and South side by side
    A contest electing one of Alice, Bob and Carol by instant-runoff
    The fixed voters in North and South side by side

The fixed voters in North and South side by side
    The areas North and South stand side by side
    The voters of North prefer    @{NORTH VOTERS}
    The voters of South prefer    @{SOUTH VOTERS}
