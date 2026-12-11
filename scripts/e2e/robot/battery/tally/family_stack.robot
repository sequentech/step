# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Selected rows of the tally family as complete elections on the isolated stack.
...
...              The fixed voters of fixed_intention.resource sign in, cast encrypted ballots, a clerk
...              enters South's paper count through step-cli, a supervisor reviews it, the trustees
...              tally, and the stored results are read from Hasura. Rows S1 to S4 are the
...              four corners of paper-count status against area structure.
Resource         fixed_intention.resource
Library          TallyStack.py
Test Template    Hold the election with
Test Teardown    Archive the election event and remove the local fixture
Test Timeout     45 minutes
Test Tags        layer:tally-behaviour    lane-stack    family:tally-rollup    scope:tally_sheet    scope:area

*** Test Cases ***                                                       STRUCTURE       NORTH WEIGHT    ALGORITHM             PAPER COUNT              CONTEST                     WINNER    SOUTH ALONE                 REGION
S1 Full election on the stack: a pending paper count leaves side-by-side areas unchanged            side by side    1               plurality-at-large    entered, not reviewed    Alice 4, Bob 3, Carol 2     Alice     Alice 1, Bob 2, Carol 2     none
S2 Full election on the stack: an approved paper count changes the winner for side-by-side areas    side by side    1               plurality-at-large    approved PAPER           Alice 4, Bob 5, Carol 2     Bob       Alice 1, Bob 4, Carol 2     none
S3 Full election on the stack: a pending paper count leaves the Region roll-up unchanged            inside Region   1               plurality-at-large    entered, not reviewed    Alice 4, Bob 3, Carol 2     Alice     Alice 1, Bob 2, Carol 2     Alice 4, Bob 3, Carol 2
S4 Full election on the stack: an approved paper count reaches the Region roll-up                   inside Region   1               plurality-at-large    approved PAPER           Alice 4, Bob 5, Carol 2     Bob       Alice 1, Bob 4, Carol 2     Alice 4, Bob 5, Carol 2
S5 Full election on the stack: north's weight of 3 outweighs an approved POSTAL count               side by side    3               plurality-at-large    approved POSTAL          Alice 10, Bob 7, Carol 2    Alice     Alice 1, Bob 4, Carol 2     none
S6 Full election on the stack: instant runoff transfers Carol's ballots and elects Bob 5 to 4       side by side    1               instant-runoff        none                     Alice 4, Bob 5, Carol 0     Bob       no check                    none
    [Tags]    scope:area.annotations
S7 Full election on the stack: a disapproved paper count is left out of the tally                   side by side    1               plurality-at-large    disapproved PAPER        Alice 4, Bob 3, Carol 2     Alice     Alice 1, Bob 2, Carol 2     none
S8 Full election on the stack: north's weight of 3 outweighs the same approved PAPER count as S2    side by side    3               plurality-at-large    approved PAPER           Alice 10, Bob 7, Carol 2    Alice     Alice 1, Bob 4, Carol 2     none

*** Keywords ***
Hold the election with
    [Arguments]    ${structure}    ${north weight}    ${algorithm}    ${paper}    ${contest}    ${winner}    ${south}    ${region}
    Given a synthetic mayoral election counted by ${algorithm}
    And the areas are arranged ${structure}
    And North's weight is ${north weight}
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the administrator imports the election event
    And the effective configuration is recorded in the log
    And the trustees complete the automatic key ceremony
    And the administrator publishes the ballot
    And the ballot style published for North carries the weight ${north weight}
    And the administrator sets online voting to OPEN
    And every voter casts their preference
    And South's paper count is ${paper}
    And the administrator closes voting and completes the tally
    Then the stored contest totals read ${contest}
    And the stored winner is ${winner}
    And South's stored results read ${south}
    And the stored Region roll-up is ${region}

The areas are arranged ${structure}
    IF    $structure == 'side by side'
        The areas North and South stand side by side
    ELSE
        The areas North and South are children of Region
    END

North's weight is ${weight}
    IF    $weight != '1'
        North carries the area weight ${weight}
    END

The ballot style published for North carries the weight ${weight}
    IF    $weight == '1'
        The ballot style published for North has "area_annotations" null
    ELSE
        The ballot style published for North has "area_annotations.weight" ${weight}
    END

South's paper count is ${paper}
    IF    $paper == 'none'
        RETURN
    END
    ${channel}=    Evaluate    $paper.split()[-1] if $paper.split()[-1] in ('PAPER', 'POSTAL', 'IN_PERSON') else 'PAPER'
    A clerk enters the South ${channel} tally sheet for South counting    &{SOUTH PAPER COUNT}
    IF    $paper.startswith('approved')
        A supervisor approves the South tally sheet
        The stored South tally sheet has    status=APPROVED    reviewed=True    channel=${channel}
    ELSE IF    $paper.startswith('disapproved')
        A supervisor disapproves the South tally sheet
        The stored South tally sheet has    status=DISAPPROVED    reviewed=True
    ELSE
        The stored South tally sheet has    status=PENDING    reviewed=False
    END

South's stored results read ${south}
    IF    $south != 'no check'
        The stored results of South alone read ${south}
    END

The stored Region roll-up is ${region}
    IF    $region == 'none'
        The stored area results come only from North and South
    ELSE
        The stored results of Region include the roll-up ${region}
    END
