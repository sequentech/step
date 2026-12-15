# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    Selected rows of the tally family as complete elections on the isolated stack.
...
...              The fixed voters of fixed_intention.resource sign in, cast encrypted ballots, a clerk
...              enters South's paper count through step-cli, a supervisor reviews it, the trustees
...              tally, and the stored results are read from Hasura. Rows S1 to S4 are the
...              four corners of paper-count status against area structure.
...
...              The stored area results hold each area's own count only: windmill stores what
...              velvet's read_reports returns (packages/velvet/src/cli/state.rs:141,
...              packages/windmill/src/services/ceremonies/results.rs:122-190), and read_reports reads
...              every area without its children's roll-up
...              (packages/velvet/src/pipes/generate_reports/generate_reports.rs:698-704). Region has no
...              voters and no paper count of its own, so it stores Alice 0, Bob 0, Carol 0. The roll-up
...              of North and South is observed in velvet (area_settings_count.robot, family_count.robot).
Resource         fixed_intention.resource
Library          TallyStack.py
Test Template    Hold the election with
Test Teardown    Archive the election event and remove the local fixture
Test Timeout     45 minutes
Test Tags        layer:tally-behaviour    lane-stack    family:tally-rollup    scope:tally_sheet    scope:area

*** Test Cases ***                                                       STRUCTURE       NORTH WEIGHT    ALGORITHM             PAPER COUNT              CONTEST                     WINNER    SOUTH ALONE                 REGION ALONE
S1 Full election on the stack: a pending paper count leaves side-by-side areas unchanged            side by side    1               plurality-at-large    entered, not reviewed    Alice 4, Bob 3, Carol 2     Alice     Alice 1, Bob 2, Carol 2     none
S2 Full election on the stack: an approved paper count changes the winner for side-by-side areas    side by side    1               plurality-at-large    approved PAPER           Alice 4, Bob 5, Carol 2     Bob       Alice 1, Bob 4, Carol 2     none
S3 Full election on the stack: a pending paper count leaves nested areas unchanged and Region stores only its own empty result    inside Region   1               plurality-at-large    entered, not reviewed    Alice 4, Bob 3, Carol 2     Alice     Alice 1, Bob 2, Carol 2     Alice 0, Bob 0, Carol 0
S4 Full election on the stack: an approved paper count changes the winner and Region stores only its own empty result    inside Region   1               plurality-at-large    approved PAPER           Alice 4, Bob 5, Carol 2     Bob       Alice 1, Bob 4, Carol 2     Alice 0, Bob 0, Carol 0
S5 Full election on the stack: north's weight of 3 outweighs an approved POSTAL count               side by side    3               plurality-at-large    approved POSTAL          Alice 10, Bob 7, Carol 2    Alice     Alice 1, Bob 4, Carol 2     none
    [Tags]    scope:area.annotations
S6 Full election on the stack: instant runoff transfers Carol's ballots and elects Bob 5 to 4 while a PAPER count is pending    side by side    1               instant-runoff        entered, not reviewed    Alice 4, Bob 5, Carol 0     Bob       no candidate totals, 5 valid ballots    none
S7 Full election on the stack: a disapproved paper count is left out of the tally                   side by side    1               plurality-at-large    disapproved PAPER        Alice 4, Bob 3, Carol 2     Alice     Alice 1, Bob 2, Carol 2     none
S8 Full election on the stack: north's weight of 3 outweighs the same approved PAPER count as S2    side by side    3               plurality-at-large    approved PAPER           Alice 10, Bob 7, Carol 2    Alice     Alice 1, Bob 4, Carol 2     none
    [Tags]    scope:area.annotations
S9 Full election on the stack: instant runoff inside Region with North's weight of 3 elects Alice outright while a POSTAL count is pending    inside Region   3               instant-runoff        pending POSTAL           Alice 10, Bob 5, Carol 2    Alice     no candidate totals, 5 valid ballots    no candidate totals
    [Tags]    scope:area.annotations
S10 Full election on the stack: an approved POSTAL count changes the winner for nested areas    inside Region   1               plurality-at-large    approved POSTAL          Alice 4, Bob 5, Carol 2     Bob       Alice 1, Bob 4, Carol 2     Alice 0, Bob 0, Carol 0
S11 Full election on the stack: instant runoff without any paper count stores each area's valid ballots without candidate totals    side by side    1               instant-runoff        none                     Alice 4, Bob 5, Carol 0     Bob       no candidate totals, 5 valid ballots    none
S12 Full election on the stack: an approved IN_PERSON count changes the winner for side-by-side areas    side by side    1               plurality-at-large    approved IN_PERSON       Alice 4, Bob 5, Carol 2     Bob       Alice 1, Bob 4, Carol 2     none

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
    And North's own stored results under ${algorithm} with weight ${north weight}
    And Region's own stored results are ${region}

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
    ${channel}=    Evaluate    next((word for word in $paper.split() if word in ('PAPER', 'POSTAL', 'IN_PERSON')), 'PAPER')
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
    IF    $south.startswith('no candidate totals, ')
        ${count}=    Evaluate    $south.split(', ')[1].split()[0]
        The stored results of South list no candidate totals and count ${count} valid ballots
    ELSE
        The stored results of South alone read ${south}
    END

North's own stored results under ${algorithm} with weight ${weight}
    [Documentation]    Counted by hand: North's ballots are Alice, Alice, Alice, Bob, each counted ${weight} times
    ...    under plurality. Under instant runoff North stores no candidate totals and its four ballots stay
    ...    four valid ballots whatever its weight: velvet gives each ballot the area weight without
    ...    repeating it (packages/velvet/src/pipes/do_tally/do_tally.rs:83-95,515-522; tally.rs:77-91)
    ...    and counts valid ballots, not weight (counting_algorithm/instant_runoff.rs:110-134).
    IF    $algorithm == 'instant-runoff'
        The stored results of North list no candidate totals and count 4 valid ballots
    ELSE IF    $weight == '1'
        The stored results of North alone read Alice 3, Bob 1, Carol 0
    ELSE
        The stored results of North alone read Alice 9, Bob 3, Carol 0
    END

Region's own stored results are ${region}
    IF    $region == 'none'
        The stored area results come only from North and South
    ELSE IF    $region == 'no candidate totals'
        The stored results of Region list no candidate totals
    ELSE
        The stored results of Region alone read ${region}
    END
