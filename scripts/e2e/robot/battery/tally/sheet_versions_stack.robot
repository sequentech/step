# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    A corrected paper count replaces the one it corrects in the tally.
...
...              Hand count: the fixed voters give Alice 4, Bob 3, Carol 2. The first South count
...              (Alice 0, Bob 2, Carol 0) is approved, then corrected to Alice 1, Bob 0, Carol 0 and
...              the correction approved. Counting only the correction gives Alice 5, Bob 3, Carol 2;
...              counting both would give Alice 5, Bob 5, Carol 2.
Resource         fixed_intention.resource
Library          TallyStack.py
Test Teardown    Archive the election event and remove the local fixture
Test Timeout     45 minutes
Test Tags        lane-stack    scope:tally_sheet    family:tally-rollup

*** Test Cases ***
The full election on the stack tallies only the latest approved version of a paper count
    [Tags]    layer:tally-behaviour
    Given a synthetic mayoral election counted by plurality-at-large
    And the areas North and South stand side by side
    And the voters of North prefer    @{NORTH VOTERS}
    And the voters of South prefer    @{SOUTH VOTERS}
    When the administrator imports the election event
    And the administrator prepares the election and opens online voting
    And every voter casts their preference
    And a clerk enters the first PAPER tally sheet for South counting    &{SOUTH PAPER COUNT}
    And a supervisor approves the first tally sheet
    And a clerk enters the corrected PAPER tally sheet for South counting    Alice=1    Bob=0    Carol=0
    And a supervisor approves the corrected tally sheet
    And the administrator closes voting and completes the tally
    Then the stored contest totals read Alice 5, Bob 3, Carol 2
    And the stored winner is Alice
    And the stored results of South alone read Alice 2, Bob 2, Carol 2
    And the stored results of North alone read Alice 3, Bob 1, Carol 0
