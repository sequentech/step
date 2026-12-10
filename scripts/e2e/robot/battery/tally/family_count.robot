# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Five tally settings, one fixed set of voters, counted by the release velvet binary.
...
...              The settings: how the areas are arranged (side by side, or both inside Region),
...              North's area weight (1 or 3), the counting algorithm (plurality or instant runoff),
...              whether South's paper count is approved, and the channel it was entered for
...              (PAPER or POSTAL). Only approved, reviewed sheets reach velvet
...              (windmill/src/postgres/tally_sheet.rs:56-73), so a pending sheet is a row
...              without a sheet here; the status filter itself is observed in the stack suite.
...              Every expected figure was counted by hand (see fixed_intention.resource).
...              Rows tagged characterization record behaviour whose intended result is not
...              settled: paper counts in an instant-runoff contest are added to the final round,
...              and a Region roll-up of ranked ballots lists the paper totals as its only candidate totals.
Resource         fixed_intention.resource
Library          VelvetCount.py
Test Template    Count the fixed voters
Test Teardown    Remove the count's working files
Test Tags        lane-core    family:tally-rollup    scope:area    scope:area.annotations    scope:tally_sheet

*** Test Cases ***                                                                    STRUCTURE       NORTH WEIGHT    ALGORITHM             PAPER        CONTEST                       WINNER    NORTH ALONE              REGION
F01 Plurality, areas side by side, weight 1, paper count pending                      side by side    1               plurality-at-large    pending      Alice 4, Bob 3, Carol 2       Alice     Alice 3, Bob 1, Carol 0    none
F02 Plurality, areas side by side, weight 1, approved PAPER count                     side by side    1               plurality-at-large    PAPER        Alice 4, Bob 5, Carol 2       Bob       Alice 3, Bob 1, Carol 0    none
F03 Plurality, areas side by side, weight 1, approved POSTAL count                    side by side    1               plurality-at-large    POSTAL       Alice 4, Bob 5, Carol 2       Bob       Alice 3, Bob 1, Carol 0    none
F04 Plurality, areas side by side, North weight 3, paper count pending                side by side    3               plurality-at-large    pending      Alice 10, Bob 5, Carol 2      Alice     Alice 9, Bob 3, Carol 0    none
F05 Plurality, areas side by side, North weight 3, approved PAPER count               side by side    3               plurality-at-large    PAPER        Alice 10, Bob 7, Carol 2      Alice     Alice 9, Bob 3, Carol 0    none
F06 Plurality, areas side by side, North weight 3, approved POSTAL count              side by side    3               plurality-at-large    POSTAL       Alice 10, Bob 7, Carol 2      Alice     Alice 9, Bob 3, Carol 0    none
F07 Plurality, areas inside Region, weight 1, paper count pending                     inside Region   1               plurality-at-large    pending      Alice 4, Bob 3, Carol 2       Alice     Alice 3, Bob 1, Carol 0    Alice 4, Bob 3, Carol 2
F08 Plurality, areas inside Region, weight 1, approved PAPER count                    inside Region   1               plurality-at-large    PAPER        Alice 4, Bob 5, Carol 2       Bob       Alice 3, Bob 1, Carol 0    Alice 4, Bob 5, Carol 2
F09 Plurality, areas inside Region, weight 1, approved POSTAL count                   inside Region   1               plurality-at-large    POSTAL       Alice 4, Bob 5, Carol 2       Bob       Alice 3, Bob 1, Carol 0    Alice 4, Bob 5, Carol 2
F10 Plurality, areas inside Region, North weight 3, paper count pending               inside Region   3               plurality-at-large    pending      Alice 10, Bob 5, Carol 2      Alice     Alice 9, Bob 3, Carol 0    Alice 10, Bob 5, Carol 2
F11 Plurality, areas inside Region, North weight 3, approved PAPER count              inside Region   3               plurality-at-large    PAPER        Alice 10, Bob 7, Carol 2      Alice     Alice 9, Bob 3, Carol 0    Alice 10, Bob 7, Carol 2
F12 Plurality, areas inside Region, North weight 3, approved POSTAL count             inside Region   3               plurality-at-large    POSTAL       Alice 10, Bob 7, Carol 2      Alice     Alice 9, Bob 3, Carol 0    Alice 10, Bob 7, Carol 2
F13 Instant runoff, areas side by side, weight 1, paper count pending                 side by side    1               instant-runoff        pending      Alice 4, Bob 5, Carol 0       Bob       no candidate totals      none
F14 Instant runoff, areas side by side, North weight 3, paper count pending           side by side    3               instant-runoff        pending      Alice 10, Bob 5, Carol 2      Alice     no candidate totals      none
F15 Instant runoff, areas inside Region, weight 1, paper count pending                inside Region   1               instant-runoff        pending      Alice 4, Bob 5, Carol 0       Bob       no candidate totals      no candidate totals
F16 Instant runoff, areas inside Region, North weight 3, paper count pending          inside Region   3               instant-runoff        pending      Alice 10, Bob 5, Carol 2      Alice     no candidate totals      no candidate totals
F17 Instant runoff, areas side by side, weight 1, approved PAPER count adds to the final round    side by side    1    instant-runoff    PAPER    Alice 4, Bob 7, Carol 0    Bob    no candidate totals    none
    [Tags]    characterization
F18 Instant runoff, areas side by side, North weight 3, approved POSTAL count adds to the final round    side by side    3    instant-runoff    POSTAL    Alice 10, Bob 7, Carol 2    Alice    no candidate totals    none
    [Tags]    characterization
F19 Instant runoff, areas inside Region, weight 1, approved POSTAL count is the only candidate total in the Region roll-up    inside Region    1    instant-runoff    POSTAL    Alice 4, Bob 7, Carol 0    Bob    no candidate totals    Alice 0, Bob 2, Carol 0
    [Tags]    characterization
F20 Instant runoff, areas inside Region, North weight 3, approved PAPER count is the only candidate total in the Region roll-up    inside Region    3    instant-runoff    PAPER    Alice 10, Bob 7, Carol 2    Alice    no candidate totals    Alice 0, Bob 2, Carol 0
    [Tags]    characterization

*** Keywords ***
Count the fixed voters
    [Arguments]    ${structure}    ${north weight}    ${algorithm}    ${paper}    ${contest}    ${winner}    ${north}    ${region}
    Given a contest electing one of Alice, Bob and Carol by ${algorithm}
    And the areas are arranged ${structure}
    And North carries the area weight ${north weight}
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    And South's paper count is ${paper}
    When the count runs
    Then the contest totals read ${contest}
    And the contest winner is ${winner}
    And the weight velvet applied to North is ${north weight}
    And North's own results read ${north}
    And the Region roll-up is ${region}
    And the paper count appears in the contest breakdown only when ${paper}

The areas are arranged ${structure}
    IF    $structure == 'side by side'
        The areas North and South stand side by side
    ELSE
        The areas North and South are children of Region
    END

South's paper count is ${paper}
    IF    $paper != 'pending'
        South has an approved ${paper} tally sheet counting    &{SOUTH PAPER COUNT}
    END

North's own results read ${north}
    IF    $north == 'no candidate totals'
        The results of North list no candidate totals
    ELSE
        The results of North alone read ${north}
    END

The Region roll-up is ${region}
    IF    $region == 'none'
        No area reports a roll-up of child areas
    ELSE IF    $region == 'no candidate totals'
        The Region roll-up lists no candidate totals
    ELSE
        The Region roll-up of its child areas reads ${region}
    END

The paper count appears in the contest breakdown only when ${paper}
    IF    $paper == 'pending'
        The contest has no tally sheet breakdown
    ELSE
        The ${paper} tally sheet breakdown of the contest is    &{SOUTH PAPER COUNT}
    END
